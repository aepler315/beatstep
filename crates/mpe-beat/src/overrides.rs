//! Analysis overrides (05 sec 10), applied in order to a copy of a BeatArtifact.
//!
//! Structure ops (`move_section_boundary`, `set_free_play`, `relabel`) are kept for the
//! structure stage (06 sec 8) and do not change the beat grid. Overrides are never rejected.

use mpe_core::{Diag, Diagnostics, Outcome};
use serde_json::{json, Value};

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

struct Grid {
    beats: Vec<i64>,
    conf: Vec<i64>,
    inten: Vec<i64>,
    down: Vec<i64>,
}

impl Grid {
    fn norm_down(&mut self) {
        let n = self.beats.len() as i64;
        self.down.retain(|&d| d >= 0 && d < n);
        self.down.sort();
        self.down.dedup();
    }
}

/// Most beats an override may leave: four hours at 1000 BPM. Doubling past it is skipped with
/// `OVR_LIMIT`, so a small override file (thirty `tempo_double` ops on two beats far apart)
/// cannot ask for a billion beats (SPEC-NOTES 24f).
pub const MAX_OVERRIDE_BEATS: usize = 1 << 18;

fn tempo_double(g: &mut Grid) {
    let n = g.beats.len();
    let (mut b, mut c, mut t) = (Vec::with_capacity(2 * n), Vec::new(), Vec::new());
    // `pos[i]` = index of old beat `i` in the new grid, for remapping downbeats.
    let mut pos = Vec::with_capacity(n);
    for i in 0..n {
        pos.push(b.len() as i64);
        b.push(g.beats[i]);
        c.push(g.conf.get(i).copied().unwrap_or(0));
        t.push(g.inten.get(i).copied().unwrap_or(0));
        if i + 1 < n {
            // Only insert a midpoint strictly between its neighbours, so beats stay strictly
            // increasing when two beats are 1 sample apart (SPEC-NOTES).
            // Summed in i128, so samples near i64::MAX from an imported share cannot overflow.
            let m = ((g.beats[i] as i128 + g.beats[i + 1] as i128).div_euclid(2)) as i64;
            if m > g.beats[i] && m < g.beats[i + 1] {
                b.push(m);
                c.push(g.conf.get(i).copied().unwrap_or(0));
                t.push(g.inten.get(i).copied().unwrap_or(0));
            }
        }
    }
    g.beats = b;
    g.conf = c;
    g.inten = t;
    g.down = g.down.iter().filter_map(|&d| usize::try_from(d).ok().and_then(|d| pos.get(d).copied())).collect();
    g.norm_down();
}

fn tempo_halve(g: &mut Grid, phase: i64) {
    let old = std::mem::take(&mut g.beats);
    let kept: Vec<usize> = (0..old.len()).filter(|&i| (i as i64) % 2 == phase).collect();
    g.beats = kept.iter().map(|&i| old[i]).collect();
    g.conf = kept.iter().map(|&i| g.conf.get(i).copied().unwrap_or(0)).collect();
    g.inten = kept.iter().map(|&i| g.inten.get(i).copied().unwrap_or(0)).collect();
    // Each downbeat maps to the nearest kept beat in time, the earlier on ties. Kept beats are
    // in order, so a binary search finds the two neighbours of each downbeat (SPEC-NOTES 24g).
    let kb = &g.beats;
    g.down = g
        .down
        .iter()
        .filter_map(|&d| {
            let t = *old.get(usize::try_from(d).ok()?)?;
            if kb.is_empty() {
                return None;
            }
            let hi = kb.partition_point(|&x| x < t);
            let after = (hi < kb.len()).then_some(hi);
            // The first of any equal beats before `t`, as a left-to-right scan would pick.
            let before = hi.checked_sub(1).map(|j| kb.partition_point(|&x| x < kb[j]));
            match (before, after) {
                (Some(b), Some(a)) => Some(if t.abs_diff(kb[b]) <= kb[a].abs_diff(t) { b } else { a } as i64),
                (Some(b), None) => Some(b as i64),
                (None, a) => a.map(|a| a as i64),
            }
        })
        .collect();
    g.norm_down();
}

fn set_meter(g: &mut Grid, meter: i64, from_bar: i64) {
    let meter = meter.max(1);
    // A bar past the downbeats is a no-op. The index is checked before it narrows to `usize`,
    // which is 32 bits on wasm32: there `as usize` wrapped 2^32 to bar 0 (SPEC-NOTES 24m).
    let Some(&start) = usize::try_from(from_bar.max(0)).ok().and_then(|i| g.down.get(i)) else { return };
    let mut d: Vec<i64> = g.down.iter().copied().filter(|&x| x < start).collect();
    let mut x = start;
    while x < g.beats.len() as i64 {
        d.push(x);
        x = x.saturating_add(meter);
    }
    g.down = d;
    g.norm_down();
}

/// Add `s` to every sample, clamp at 0, and drop entries that are not after the previous kept
/// one. Returns the kept indices.
fn nudge(xs: &[i64], s: i64) -> Vec<usize> {
    let mut keep = Vec::new();
    let mut prev: Option<i64> = None;
    for (i, &x) in xs.iter().enumerate() {
        let v = x.saturating_add(s).max(0);
        if prev.is_none_or(|p| v > p) {
            keep.push(i);
            prev = Some(v);
        }
    }
    keep
}

fn nudge_all(art: &mut Value, g: &mut Grid, s: i64) {
    let keep = nudge(&g.beats, s);
    let mut remap = vec![-1i64; g.beats.len()];
    for (j, &i) in keep.iter().enumerate() {
        remap[i] = j as i64;
    }
    g.beats = keep.iter().map(|&i| g.beats[i].saturating_add(s).max(0)).collect();
    g.conf = keep.iter().map(|&i| g.conf.get(i).copied().unwrap_or(0)).collect();
    g.inten = keep.iter().map(|&i| g.inten.get(i).copied().unwrap_or(0)).collect();
    g.down = g.down.iter().filter_map(|&d| remap.get(d as usize).copied().filter(|&r| r >= 0)).collect();
    g.norm_down();
    // Onsets move with the beats; free regions move too so they stay on the same music.
    let on: Vec<(i64, i64)> = art["onsets"]
        .as_array()
        .map(|a| a.iter().map(|p| (p[0].as_i64().unwrap_or(0), p[1].as_i64().unwrap_or(0))).collect())
        .unwrap_or_default();
    let t: Vec<i64> = on.iter().map(|p| p.0).collect();
    let k = nudge(&t, s);
    art["onsets"] = Value::Array(k.iter().map(|&i| json!([on[i].0.saturating_add(s).max(0), on[i].1])).collect());
    let fr: Vec<Value> = art["free_regions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let (x, y) = (p[0].as_i64()?.saturating_add(s).max(0), p[1].as_i64()?.saturating_add(s).max(0));
                    if y > x {
                        Some(json!([x, y]))
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    art["free_regions"] = Value::Array(fr);
}

/// Apply an `mpe.override/1` to a BeatArtifact. The result gets a fresh id and records
/// `override_id`.
pub fn apply(beats: &Value, ovr: &Value) -> Outcome<Value> {
    let mut diags = Diagnostics::new();
    let mut art = beats.clone();
    let mut g = Grid {
        beats: ints(&art["beats"]),
        conf: ints(&art["beat_confidence"]),
        inten: ints(&art["beat_intensity"]),
        down: ints(&art["downbeats"]),
    };
    // Imported downbeats are beat indices: one that names no beat is dropped before any op,
    // since `set_meter` counts up from it and a remap indexes by it (SPEC-NOTES 24l).
    g.norm_down();
    for op in ovr["ops"].as_array().cloned().unwrap_or_default() {
        match op["op"].as_str() {
            Some("tempo_double") => {
                let n = g.beats.len();
                if n + n.saturating_sub(1) > MAX_OVERRIDE_BEATS {
                    diags.push(Diag::warning(
                        "OVR_LIMIT",
                        format!("Doubling the tempo again would pass {MAX_OVERRIDE_BEATS} beats, so it was skipped."),
                    ));
                } else {
                    tempo_double(&mut g)
                }
            }
            Some("tempo_halve") => tempo_halve(&mut g, op["phase"].as_i64().unwrap_or(0).clamp(0, 1)),
            Some("shift_downbeat") => {
                let k = op["beats"].as_i64().unwrap_or(0);
                g.down = g.down.iter().map(|d| d.saturating_add(k)).collect();
                g.norm_down();
            }
            Some("set_meter") => {
                set_meter(&mut g, op["meter"].as_i64().unwrap_or(4), op["from_bar"].as_i64().unwrap_or(0))
            }
            Some("nudge_all") => nudge_all(&mut art, &mut g, op["samples"].as_i64().unwrap_or(0)),
            _ => {} // structure ops: applied in 06 sec 8
        }
    }
    if g.beats.is_empty() {
        diags.push(Diag::warning("OVR_EMPTY_GRID", "These changes leave no beats, so the level will be free play."));
    }
    art["beats"] = json!(g.beats);
    art["beat_confidence"] = json!(g.conf);
    art["beat_intensity"] = json!(g.inten);
    art["downbeats"] = json!(g.down);
    art["override_id"] =
        ovr.get("id").cloned().unwrap_or_else(|| Value::String(mpe_core::content_id(ovr).unwrap_or_default()));
    let mut d = art["diagnostics"].as_array().cloned().unwrap_or_default();
    d.extend(diags.iter().map(|x| serde_json::to_value(x).unwrap_or(Value::Null)));
    art["diagnostics"] = Value::Array(d);
    if let Some(m) = art.as_object_mut() {
        m.remove("id");
    }
    match mpe_core::content_id(&art) {
        Ok(id) => art["id"] = Value::String(id),
        Err(e) => {
            diags.push(Diag::error("OVR_INTERNAL", e.to_string()));
            return Outcome::fail(diags);
        }
    }
    Outcome::ok(art, diags)
}
