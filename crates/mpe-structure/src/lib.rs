//! `mpe-structure`: hierarchical musical structure (spec 06). Bars come from the beat
//! artifact's downbeats; phrases and sections are chosen by two dynamic programs over
//! bar-level boundary evidence; sections are labelled by average-linkage clustering of a
//! transposition-invariant segment similarity.

pub mod features;
pub mod segment;
pub mod selftest;
pub mod ssm;

use mpe_beat::frontend::{self, Features};
use mpe_core::{quantize, round_div, Diag, Diagnostics, Outcome};
use mpe_ingest::CanonicalAudio;
use serde_json::{json, Value};

pub const STRUCTURE_VERSION: &str = "mpe-structure/1.0.0";
/// Bars in a song below which it is one section (06 sec 6).
pub const SHORT_BARS: usize = 8;
/// Most bars the bar-by-bar comparison takes: its two `n × n` matrices of `f64` (the SSM and its
/// prefix sums) then need about 256 MiB. A longer song gets fixed sections instead of running
/// out of wasm32 memory (SPEC-NOTES 68f).
pub const MAX_SSM_BARS: usize = 4096;
/// Bars per section when a song is too long to compare bar by bar: 8 phrases of 4 bars.
pub const LONG_SECTION_BARS: usize = 32;
pub const MAX_METER: usize = 16;

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

/// Bars `(start_beat, meter)` from downbeat indexes (06 sec 1). Beats before the first
/// downbeat are the pickup and belong to no bar. A span longer than 16 beats is cut into bars
/// of the previous meter (4 at the start). With no downbeats, bars of 4 from beat 0.
pub fn bars_from(n: usize, downbeats: &[i64]) -> (Vec<(usize, usize)>, bool) {
    // checked conversion: `x as usize` would wrap on 32-bit targets (wasm32) and keep an index
    // that 64-bit targets drop (spec 04)
    let mut d: Vec<usize> = downbeats.iter().filter_map(|&x| usize::try_from(x).ok()).filter(|&x| x < n).collect();
    d.sort();
    d.dedup();
    let none = d.is_empty() && n > 0;
    if none {
        d = (0..n).step_by(4).collect();
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut prev = 4;
    for (k, &s) in d.iter().enumerate() {
        let e = d.get(k + 1).copied().unwrap_or(n);
        let mut at = s;
        let long = e - s > MAX_METER;
        if long {
            // a gap in the downbeats: bars of the previous meter, the last one takes the rest
            while e - at > prev {
                out.push((at, prev));
                at += prev;
            }
        }
        let m = (e - at).max(1);
        out.push((at, m));
        if d.get(k + 1).is_some() && !long {
            prev = m;
        }
    }
    (out, none)
}

/// What the analysis decided, before it becomes an artifact. Overrides edit this.
#[derive(Debug, Clone)]
pub struct Model {
    pub bars: Vec<(usize, usize)>,
    pub phrases: Vec<(usize, usize)>,
    /// `(start_phrase, phrases, cluster, free_play override)`.
    pub sections: Vec<(usize, usize, usize, Option<bool>)>,
    pub evidence: Vec<f64>,
    /// σ between sections, by section index; recomputed when an override moves a boundary.
    pub sigma: Vec<Vec<f64>>,
    /// The bar vectors σ is computed from (empty when the song is too short for sections).
    pub bar_vectors: Vec<[f64; features::DIM]>,
}

/// Each section's bars as `(first_bar, bars)`.
fn section_spans(m: &Model) -> Vec<(usize, usize)> {
    let k = m.bars.len();
    let phrase_bar = |p: usize| m.phrases.get(p).map(|x| x.0).unwrap_or(k);
    m.sections
        .iter()
        .map(|&(sp, np, _, _)| {
            let a = phrase_bar(sp);
            (a, phrase_bar(sp + np).saturating_sub(a))
        })
        .collect()
}

/// The analysis itself, from precomputed features.
pub fn analyze_model(f: &Features, pcm: &[f32], beats: &[i64], downbeats: &[i64], diags: &mut Diagnostics) -> Model {
    let (bars, no_down) = bars_from(beats.len(), downbeats);
    if no_down {
        diags.push(Diag::warning(
            "STR_NO_DOWNBEATS",
            "No bar lines were found, so bars of 4 beats were assumed. You can set the meter in the level settings.",
        ));
    }
    let k = bars.len();
    if k == 0 {
        diags.push(Diag::info("STR_SHORT_SONG", "This song is very short, so it is one section."));
        return Model { bars, phrases: vec![], sections: vec![], evidence: vec![], sigma: vec![], bar_vectors: vec![] };
    }
    let v = features::bar_vectors(f, pcm, beats, &bars);
    if k > MAX_SSM_BARS {
        return long_song_model(bars, v, diags);
    }
    let s = ssm::ssm(&v);
    let e = ssm::evidence(&s);
    if k < SHORT_BARS {
        diags.push(Diag::info("STR_SHORT_SONG", "This song is very short, so it is one section."));
        let phrases: Vec<(usize, usize)> = (0..k).step_by(4).map(|b| (b, 4.min(k - b))).collect();
        let np = phrases.len();
        return Model {
            bars,
            phrases,
            sections: vec![(0, np, 0, None)],
            evidence: e,
            sigma: vec![vec![1.0]],
            bar_vectors: vec![],
        };
    }
    let phrases = segment::phrase_dp(&e);
    let secs = segment::section_dp(&phrases, &e, &s);
    let mut m = Model {
        bars,
        phrases,
        sections: secs.iter().map(|&(sp, np)| (sp, np, 0, None)).collect(),
        evidence: e,
        sigma: vec![],
        bar_vectors: v,
    };
    m.sigma = segment::sigma_matrix(&section_spans(&m), &m.bar_vectors);
    let cl = segment::cluster(&m.sigma, segment::THETA);
    for (sec, c) in m.sections.iter_mut().zip(cl) {
        sec.2 = c;
    }
    m
}

/// A song with more than `MAX_SSM_BARS` bars: phrases of 4 bars, sections of
/// `LONG_SECTION_BARS` (the last takes the rest), no boundary evidence, and labels from the σ
/// between section mean vectors, which needs memory linear in the bars (SPEC-NOTES 68f).
fn long_song_model(bars: Vec<(usize, usize)>, v: Vec<[f64; features::DIM]>, diags: &mut Diagnostics) -> Model {
    let k = bars.len();
    diags.push(Diag::warning(
        "STR_TOO_LONG",
        format!(
            "This song has more than {MAX_SSM_BARS} bars, too many to compare bar by bar, so its sections are every {LONG_SECTION_BARS} bars."
        ),
    ));
    let phrases: Vec<(usize, usize)> = (0..k).step_by(4).map(|b| (b, 4.min(k - b))).collect();
    let per = LONG_SECTION_BARS / 4;
    let np = phrases.len();
    let mut m = Model {
        bars,
        phrases,
        sections: (0..np).step_by(per).map(|p| (p, per.min(np - p), 0, None)).collect(),
        evidence: vec![0.0; k],
        sigma: vec![],
        bar_vectors: vec![],
    };
    let means: Vec<[f64; features::DIM]> = section_spans(&m)
        .iter()
        .map(|&(a, n)| {
            let mut s = [0.0; features::DIM];
            for x in &v[a..a + n] {
                for (t, y) in s.iter_mut().zip(x) {
                    *t += y;
                }
            }
            s.iter_mut().for_each(|t| *t /= n.max(1) as f64);
            s
        })
        .collect();
    let norms: Vec<f64> = means.iter().map(ssm::norm).collect();
    // Transposition-invariant like `segment::sigma`: the best of the 12 chroma rotations, worked
    // out once per pair and mirrored so the matrix stays exactly symmetric (SPEC-NOTES 68g).
    let s = means.len();
    m.sigma = vec![vec![1.0; s]; s];
    for i in 0..s {
        for j in i + 1..s {
            let best = (0..12)
                .map(|r| ssm::cos_shift(&means[i], norms[i], &means[j], norms[j], r))
                .fold(f64::NEG_INFINITY, f64::max);
            let sig = (best + 1.0) / 2.0;
            m.sigma[i][j] = sig;
            m.sigma[j][i] = sig;
        }
    }
    let cl = segment::cluster(&m.sigma, segment::THETA);
    for (sec, c) in m.sections.iter_mut().zip(cl) {
        sec.2 = c;
    }
    m
}

/// Apply structure override ops (06 sec 8); other ops are ignored here.
pub fn apply_ops(m: &mut Model, ops: &[Value], diags: &mut Diagnostics) {
    let spans = section_spans(m);
    for (i, op) in ops.iter().enumerate() {
        let ok = match op["op"].as_str() {
            Some("move_section_boundary") => move_boundary(m, op["section"].as_u64(), op["bars"].as_i64()),
            Some("relabel") => relabel(m, op["section"].as_u64(), op["label"].as_str()),
            Some("set_free_play") => match (section_index(m, op["section"].as_u64()), op["value"].as_bool()) {
                (Some(s), Some(v)) => {
                    m.sections[s].3 = Some(v);
                    true
                }
                _ => false,
            },
            _ => continue,
        };
        if !ok {
            diags.push(
                Diag::warning("OVR_SKIPPED", "One of your structure changes didn't fit this song, so it was left out.")
                    .at(format!("/ops/{i}")),
            );
        }
    }
    // A moved boundary moves music between two sections: their σ is taken again from the new
    // spans, so label similarity describes what the sections now hold. Labels stay as the
    // clusters and any relabel ops left them (SPEC-NOTES 68a).
    let now = section_spans(m);
    if now != spans && m.bar_vectors.len() == m.bars.len() {
        m.sigma = segment::sigma_matrix(&now, &m.bar_vectors);
    }
}

/// The index of an existing section, compared before any cast: `s as usize` would wrap on
/// 32-bit targets (wasm32), so 4294967296 would name section 0 there and no section on 64-bit
/// ones (spec 04).
fn section_index(m: &Model, section: Option<u64>) -> Option<usize> {
    section.and_then(|s| usize::try_from(s).ok()).filter(|&s| s < m.sections.len())
}

fn move_boundary(m: &mut Model, section: Option<u64>, bars: Option<i64>) -> bool {
    let (Some(s), Some(delta)) = (section_index(m, section), bars) else { return false };
    if s == 0 {
        return false;
    }
    if delta == 0 {
        return true;
    }
    let (psp, pnp, _, _) = m.sections[s - 1];
    let (sp, np, _, _) = m.sections[s];
    // candidate phrase counts and their bar lengths
    let lens: Vec<usize> = if delta > 0 {
        (0..np - 1).map(|c| m.phrases[sp + c].1).collect()
    } else {
        (0..pnp - 1).map(|c| m.phrases[psp + pnp - 1 - c].1).collect()
    };
    if lens.is_empty() {
        return false;
    }
    // saturate rather than wrap on 32-bit targets: any length past the song picks the same count
    let want = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
    let mut best = (want, 0usize); // (distance, count)
    let mut acc = 0;
    for (c, l) in lens.iter().enumerate() {
        acc += l;
        let dist = acc.abs_diff(want);
        if dist < best.0 {
            best = (dist, c + 1);
        }
    }
    let c = best.1;
    if delta > 0 {
        m.sections[s - 1].1 += c;
        m.sections[s].0 += c;
        m.sections[s].1 -= c;
    } else {
        m.sections[s - 1].1 -= c;
        m.sections[s].0 -= c;
        m.sections[s].1 += c;
    }
    true
}

fn relabel(m: &mut Model, section: Option<u64>, label: Option<&str>) -> bool {
    let (Some(s), Some(l)) = (section_index(m, section), label) else { return false };
    if l.is_empty() || l.len() > 2 || !l.bytes().all(|b| b.is_ascii_uppercase()) {
        return false;
    }
    // the cluster that currently carries `label`, else a new one
    let letters = letters_of(&m.sections);
    let target = letters
        .iter()
        .position(|x| x == l)
        .map(|i| m.sections[i].2)
        .unwrap_or_else(|| m.sections.iter().map(|x| x.2).max().unwrap_or(0) + 1);
    m.sections[s].2 = target;
    true
}

/// Labels by first appearance of each cluster.
fn letters_of(secs: &[(usize, usize, usize, Option<bool>)]) -> Vec<String> {
    let mut order: Vec<usize> = Vec::new();
    secs.iter()
        .map(|x| {
            if !order.contains(&x.2) {
                order.push(x.2);
            }
            label_of(order.iter().position(|&c| c == x.2).unwrap())
        })
        .collect()
}

/// How many labels there are: `A..Z`, then `AA..ZZ`.
pub const MAX_LABELS: usize = 26 + 26 * 26;

/// The model with at most `MAX_LABELS` clusters. Clusters past that, by first appearance, join
/// the kept cluster whose section is most like theirs (σ), or the last kept one where σ is not
/// known, with a warning: past `ZZ` the next label repeated `ZA` with another index, which the
/// invariant check refused, so the whole analysis failed (SPEC-NOTES 68c).
fn cap_labels(m: &Model, diags: &mut Diagnostics) -> Option<Model> {
    let mut order: Vec<usize> = Vec::new();
    for s in &m.sections {
        if !order.contains(&s.2) {
            order.push(s.2);
        }
    }
    if order.len() <= MAX_LABELS {
        return None;
    }
    let kept: std::collections::BTreeSet<usize> = order[..MAX_LABELS].iter().copied().collect();
    let last = order[MAX_LABELS - 1];
    let mut out = m.clone();
    let has_sigma = m.sigma.len() == m.sections.len();
    // The sections that keep their cluster: the candidates for the rest.
    let keep: Vec<usize> = (0..m.sections.len()).filter(|&j| kept.contains(&m.sections[j].2)).collect();
    let mut merged = 0;
    for i in 0..out.sections.len() {
        if kept.contains(&m.sections[i].2) {
            continue;
        }
        let target = keep
            .iter()
            .copied()
            .filter(|_| has_sigma)
            .max_by(|&a, &b| m.sigma[i][a].total_cmp(&m.sigma[i][b]).then(b.cmp(&a)))
            .map_or(last, |j| m.sections[j].2);
        out.sections[i].2 = target;
        merged += 1;
    }
    diags.push(Diag::warning(
        "STR_TOO_MANY_LABELS",
        format!(
            "This song has more different sections than there are labels ({MAX_LABELS}), so {merged} sections share the label of the most similar one."
        ),
    ));
    Some(out)
}

/// `A..Z`, then `AA, AB, …`.
pub fn label_of(i: usize) -> String {
    if i < 26 {
        ((b'A' + i as u8) as char).to_string()
    } else {
        let a = (i / 26 - 1).min(25);
        format!("{}{}", (b'A' + a as u8) as char, (b'A' + (i % 26) as u8) as char)
    }
}

/// Turn the model into a `StructureArtifact`.
pub fn assemble(m: &Model, beats_art: &Value, total: i64, diags: &mut Diagnostics) -> Value {
    let capped = cap_labels(m, diags);
    let m = capped.as_ref().unwrap_or(m);
    let beats = ints(&beats_art["beats"]);
    let inten = ints(&beats_art["beat_intensity"]);
    let free: Vec<(i64, i64)> = beats_art["free_regions"]
        .as_array()
        .map(|a| a.iter().filter_map(|r| Some((r[0].as_i64()?, r[1].as_i64()?))).collect())
        .unwrap_or_default();
    let n = beats.len();
    let letters = letters_of(&m.sections);
    let mut order: Vec<usize> = Vec::new();
    for s in &m.sections {
        if !order.contains(&s.2) {
            order.push(s.2);
        }
    }
    let bar_beat = |b: usize| m.bars.get(b).map(|x| x.0).unwrap_or(n);
    let phrase_bar = |p: usize| m.phrases.get(p).map(|x| x.0).unwrap_or(m.bars.len());
    let mut intensities = Vec::new();
    let mut out_secs = Vec::new();
    for (i, &(sp, np, c, fp)) in m.sections.iter().enumerate() {
        // the first section takes the pickup beats, the last the trailing ones
        let b0 = if i == 0 { 0 } else { bar_beat(phrase_bar(sp)) };
        let b1 = if i + 1 == m.sections.len() { n } else { bar_beat(phrase_bar(sp + np)) };
        let vals: Vec<i64> = inten.iter().skip(b0).take(b1.saturating_sub(b0)).copied().collect();
        let intensity = if vals.is_empty() {
            500
        } else {
            round_div(vals.iter().map(|&x| x as i128).sum(), vals.len() as i128) as i64
        };
        intensities.push(intensity);
        let t0 = if i == 0 { 0 } else { beats.get(b0).copied().unwrap_or(total) };
        let t1 = if i + 1 == m.sections.len() { total } else { beats.get(b1).copied().unwrap_or(total) };
        let mut covered = 0i64;
        for &(a, b) in &free {
            let (x, y) = (a.max(t0), b.min(t1));
            if y > x {
                covered += y - x;
            }
        }
        let free_play = fp.unwrap_or(t1 > t0 && 2 * covered >= t1 - t0);
        let e = m.evidence.get(phrase_bar(sp)).copied().unwrap_or(0.0);
        let li = order.iter().position(|&x| x == c).unwrap();
        let rep = m.sections[..i].iter().filter(|x| x.2 == c).count();
        out_secs.push(json!({
            "start_phrase": sp, "phrases": np, "label": letters[i], "label_index": li, "repeat_index": rep,
            "intensity": intensity, "boundary_strength": quantize::quantize_permille(e as f32, 0.0, 1.0, diags),
            "free_play": free_play,
        }));
    }
    let labels: Vec<usize> = m.sections.iter().map(|s| order.iter().position(|&x| x == s.2).unwrap()).collect();
    let nph: Vec<usize> = m.sections.iter().map(|s| s.1).collect();
    for (s, g) in out_secs.iter_mut().zip(segment::function_guess(&labels, &nph, &intensities)) {
        s["function_guess"] = g.map(Value::from).unwrap_or(Value::Null);
    }
    // label similarity: mean σ between the sections of two labels
    let nl = order.len();
    let mut ls = vec![vec![0u16; nl]; nl];
    if m.sigma.len() == m.sections.len() {
        // One pass over the section pairs, summing into each label pair's bucket in the same
        // (i, j) order as a scan per label pair, so the means are bit for bit the same; a scan
        // per label pair was O(labels² sections²) (SPEC-NOTES 68d).
        let mut sum = vec![0.0f64; nl * nl];
        let mut count = vec![0usize; nl * nl];
        for (i, &a) in labels.iter().enumerate() {
            for (j, &b) in labels.iter().enumerate() {
                sum[a * nl + b] += m.sigma[i][j];
                count[a * nl + b] += 1;
            }
        }
        for (a, row) in ls.iter_mut().enumerate() {
            for (b, cell) in row.iter_mut().enumerate() {
                let (t, c) = (sum[a * nl + b], count[a * nl + b]);
                *cell = quantize::quantize_permille((t / c.max(1) as f64) as f32, 0.0, 1.0, diags);
            }
        }
    }
    if m.sections.len() > 1 && nl == m.sections.len() {
        diags
            .push(Diag::info("STR_NO_REPETITION", "No part of this song repeats, so every section gets its own look."));
    }
    let mut art = json!({
        "schema": "mpe.structure/1",
        "version": STRUCTURE_VERSION,
        "beats_id": beats_art["id"].clone(),
        "bars": m.bars.iter().map(|&(b, mt)| json!({"start_beat": b, "meter": mt})).collect::<Vec<_>>(),
        "phrases": m.phrases.iter().map(|&(s, l)| json!({"start_bar": s, "bars": l})).collect::<Vec<_>>(),
        "sections": out_secs,
        "label_similarity": ls,
        "diagnostics": serde_json::to_value(&*diags).unwrap_or(Value::Array(vec![])),
    });
    if let Ok(id) = mpe_core::content_id(&art) {
        art["id"] = Value::String(id);
    }
    art
}

/// Structure from canonical audio and its beat artifact, with optional override ops.
pub fn analyze_structure(a: &CanonicalAudio, beats_art: &Value, ops: &[Value]) -> Outcome<Value> {
    let f = frontend::analyze(&a.pcm);
    analyze_with_features(&f, &a.pcm, beats_art, ops)
}

pub fn analyze_with_features(f: &Features, pcm: &[f32], beats_art: &Value, ops: &[Value]) -> Outcome<Value> {
    let mut diags = Diagnostics::new();
    let beats = ints(&beats_art["beats"]);
    let downs = ints(&beats_art["downbeats"]);
    let mut m = analyze_model(f, pcm, &beats, &downs, &mut diags);
    apply_ops(&mut m, ops, &mut diags);
    let art = assemble(&m, beats_art, pcm.len() as i64, &mut diags);
    if let Err(e) = check(&art) {
        diags.push(Diag::error("STR_INTERNAL", format!("structure invariants failed: {e}")));
        return Outcome::fail(diags);
    }
    Outcome::ok(art, diags)
}

/// The invariants of 06 sec 1 (STR-01).
pub fn check(art: &Value) -> Result<(), String> {
    let arr = |k: &str| art[k].as_array().cloned().unwrap_or_default();
    let (bars, phrases, sections) = (arr("bars"), arr("phrases"), arr("sections"));
    let mut prev = None;
    for (i, b) in bars.iter().enumerate() {
        let s = b["start_beat"].as_u64().ok_or(format!("bar {i}: start_beat"))?;
        let m = b["meter"].as_u64().ok_or(format!("bar {i}: meter"))?;
        if !(1..=16).contains(&m) {
            return Err(format!("bar {i}: meter {m}"));
        }
        if prev.is_some_and(|p| s <= p) {
            return Err(format!("bar {i}: start not increasing"));
        }
        prev = Some(s);
    }
    let mut next = 0u64;
    for (i, p) in phrases.iter().enumerate() {
        let s = p["start_bar"].as_u64().ok_or(format!("phrase {i}"))?;
        let l = p["bars"].as_u64().ok_or(format!("phrase {i}"))?;
        if s != next || l < 1 {
            return Err(format!("phrase {i}: not an exact partition"));
        }
        next = s + l;
    }
    if next != bars.len() as u64 {
        return Err("phrases do not cover the bars".into());
    }
    let mut next = 0u64;
    let mut seen: Vec<String> = Vec::new();
    for (i, s) in sections.iter().enumerate() {
        let sp = s["start_phrase"].as_u64().ok_or(format!("section {i}"))?;
        let np = s["phrases"].as_u64().ok_or(format!("section {i}"))?;
        if sp != next || np < 1 {
            return Err(format!("section {i}: not an exact partition"));
        }
        next = sp + np;
        let l = s["label"].as_str().ok_or(format!("section {i}: label"))?.to_string();
        if !seen.contains(&l) {
            if l != label_of(seen.len()) {
                return Err(format!("section {i}: label {l} out of first-appearance order"));
            }
            seen.push(l.clone());
        }
        if s["label_index"].as_u64() != Some(seen.iter().position(|x| *x == l).unwrap() as u64) {
            return Err(format!("section {i}: label_index"));
        }
    }
    if next != phrases.len() as u64 {
        return Err("sections do not cover the phrases".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        // 6 phrases of 4 bars in 3 sections of 2, 3 and 1 phrases
        Model {
            bars: (0..24).map(|b| (4 * b, 4)).collect(),
            phrases: (0..6).map(|p| (4 * p, 4)).collect(),
            sections: vec![(0, 2, 0, None), (2, 3, 1, None), (5, 1, 0, None)],
            evidence: vec![0.0; 24],
            sigma: vec![vec![1.0; 3]; 3],
            bar_vectors: vec![],
        }
    }

    #[test]
    fn a_moved_boundary_recomputes_section_similarity() {
        // bars that differ from each other, so σ depends on which bars a section holds
        let mut x = 7u64;
        let v: Vec<[f64; features::DIM]> = (0..24)
            .map(|_| {
                std::array::from_fn(|_| {
                    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (x >> 40) as f64 / (1u64 << 24) as f64
                })
            })
            .collect();
        let mut m = model();
        m.bar_vectors = v.clone();
        m.sigma = segment::sigma_matrix(&section_spans(&m), &v);
        let before = m.sigma.clone();
        let mut diags = Diagnostics::new();
        let ops = [
            json!({"op": "relabel", "section": 2, "label": "B"}),
            json!({"op": "move_section_boundary", "section": 1, "bars": 4}),
        ];
        apply_ops(&mut m, &ops, &mut diags);
        assert_eq!(section_spans(&m), vec![(0, 12), (12, 8), (20, 4)]);
        assert_eq!(m.sigma, segment::sigma_matrix(&[(0, 12), (12, 8), (20, 4)], &v));
        assert_ne!(m.sigma, before, "the moved phrase changes what the sections hold");
        assert_eq!(m.sections[2].2, m.sections[1].2, "the relabel is kept");
        // a move that changes nothing leaves σ alone
        let mut same = model();
        same.bar_vectors = v.clone();
        same.sigma = before.clone();
        apply_ops(&mut same, &[json!({"op": "move_section_boundary", "section": 1, "bars": 0})], &mut diags);
        assert_eq!(same.sigma, before);
    }

    #[test]
    fn a_song_past_the_bar_limit_gets_fixed_sections_without_the_ssm() {
        // 5 000 bars alternating between two kinds of 32-bar section
        let k = 5000;
        let a: [f64; features::DIM] = std::array::from_fn(|i| if i % 2 == 0 { 1.0 } else { 0.1 });
        let b: [f64; features::DIM] = std::array::from_fn(|i| if i % 2 == 1 { 1.0 } else { 0.1 });
        let v: Vec<_> = (0..k).map(|bar| if (bar / LONG_SECTION_BARS).is_multiple_of(2) { a } else { b }).collect();
        let bars: Vec<(usize, usize)> = (0..k).map(|bar| (4 * bar, 4)).collect();
        let mut diags = Diagnostics::new();
        let m = long_song_model(bars, v, &mut diags);
        assert!(diags.iter().any(|d| d.code == "STR_TOO_LONG"));
        assert_eq!(m.phrases.len(), 1250);
        assert_eq!(m.sections.len(), k.div_ceil(LONG_SECTION_BARS));
        assert_eq!(section_spans(&m).last(), Some(&(4992, 8)), "the last section takes the rest");
        assert_eq!(m.sigma.len(), m.sections.len());
        let clusters: std::collections::BTreeSet<usize> = m.sections.iter().map(|s| s.2).collect();
        assert_eq!(clusters.len(), 2, "the two kinds of section get two labels");
        assert_eq!(m.sections[0].2, m.sections[2].2);
        assert_ne!(m.sections[0].2, m.sections[1].2);
        let beats = json!({"id": "beats", "beats": (0..4 * k as i64).collect::<Vec<_>>()});
        let art = assemble(&m, &beats, 4 * k as i64 * 11_025, &mut diags);
        check(&art).unwrap();
    }

    #[test]
    fn the_long_song_fallback_matches_a_section_in_another_key() {
        // Sections A, A a semitone up, and B, repeating, past the bar limit. A and its
        // transposition differ only in chroma (σ 0.5 at rotation 0, 1.0 a semitone over), so
        // they share a label; B has other timbre and gets its own.
        let k = 5000;
        let a: [f64; features::DIM] = std::array::from_fn(|i| if i == 0 { 1.0 } else { 0.0 });
        let up: [f64; features::DIM] = std::array::from_fn(|i| if i == 1 { 1.0 } else { 0.0 });
        let b: [f64; features::DIM] = std::array::from_fn(|i| {
            if i == 0 {
                0.1
            } else if i >= 12 {
                1.0
            } else {
                0.0
            }
        });
        let v: Vec<_> = (0..k)
            .map(|bar| match (bar / LONG_SECTION_BARS) % 3 {
                0 => a,
                1 => up,
                _ => b,
            })
            .collect();
        let bars: Vec<(usize, usize)> = (0..k).map(|bar| (4 * bar, 4)).collect();
        let mut diags = Diagnostics::new();
        let m = long_song_model(bars, v, &mut diags);
        assert_eq!(m.sections[0].2, m.sections[1].2, "a section in another key keeps its label");
        assert_eq!(m.sections[0].2, m.sections[3].2);
        assert_ne!(m.sections[0].2, m.sections[2].2);
        assert_eq!(m.sections[2].2, m.sections[5].2);
        for (i, row) in m.sigma.iter().enumerate() {
            for (j, x) in row.iter().enumerate() {
                assert_eq!(x.to_bits(), m.sigma[j][i].to_bits(), "σ is symmetric");
            }
        }
    }

    #[test]
    fn section_indexes_past_u32_are_skipped_on_every_target() {
        // 2^32 and 2^32 + 1 wrap to sections 0 and 1 if cast to a 32-bit usize (wasm32)
        for s in [1u64 << 32, (1u64 << 32) + 1, u64::MAX] {
            let mut m = model();
            let before = m.sections.clone();
            let ops = [
                json!({"op": "set_free_play", "section": s, "value": true}),
                json!({"op": "move_section_boundary", "section": s, "bars": 4}),
                json!({"op": "relabel", "section": s, "label": "C"}),
            ];
            let mut diags = Diagnostics::new();
            apply_ops(&mut m, &ops, &mut diags);
            assert_eq!(m.sections, before, "section {s}");
            assert_eq!(diags.iter().filter(|d| d.code == "OVR_SKIPPED").count(), 3, "section {s}: {diags:?}");
        }
    }

    #[test]
    fn huge_boundary_moves_and_downbeats_do_not_wrap() {
        // a move of 2^32 + 4 bars moves as far as it can (2 phrases), not 4 bars (1 phrase) after wrapping
        let mut m = model();
        let mut diags = Diagnostics::new();
        apply_ops(
            &mut m,
            &[json!({"op": "move_section_boundary", "section": 1, "bars": (1i64 << 32) + 4})],
            &mut diags,
        );
        assert!(diags.is_empty(), "{diags:?}");
        let mut far = model();
        apply_ops(&mut far, &[json!({"op": "move_section_boundary", "section": 1, "bars": 1000})], &mut diags);
        assert_eq!(m.sections, far.sections);
        assert_eq!(m.sections[1], (4, 1, 1, None));
        // a downbeat at 2^32 + 4 is past the beats, not beat 4
        assert_eq!(bars_from(12, &[0, (1i64 << 32) + 4]), bars_from(12, &[0]));
    }
}
