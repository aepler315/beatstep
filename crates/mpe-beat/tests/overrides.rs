//! Spec 15 BEAT-09: each override op in 05 sec 10 on a small fixture.

use mpe_beat::overrides::apply;
use serde_json::{json, Value};

fn fixture() -> Value {
    json!({
        "schema": "mpe.beats/1",
        "beats": [100, 200, 301, 400, 500, 600, 700, 800],
        "beat_confidence": [10, 20, 30, 40, 50, 60, 70, 80],
        "beat_intensity": [1, 2, 3, 4, 5, 6, 7, 8],
        "downbeats": [0, 4],
        "onsets": [[50, 9], [100, 9], [301, 9]],
        "free_regions": [[900, 1000]],
        "diagnostics": [],
    })
}

fn run(ops: Value) -> (Value, Vec<String>) {
    let ovr = json!({ "schema": "mpe.override/1", "ops": ops });
    let out = apply(&fixture(), &ovr);
    let codes = out.diags.iter().map(|d| d.code.clone()).collect();
    (out.value.expect("overrides are never rejected"), codes)
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect()
}

#[test]
fn beat09_tempo_double() {
    let (a, _) = run(json!([{ "op": "tempo_double" }]));
    assert_eq!(ints(&a["beats"]), [100, 150, 200, 250, 301, 350, 400, 450, 500, 550, 600, 650, 700, 750, 800]);
    assert_eq!(ints(&a["beat_confidence"]), [10, 10, 20, 20, 30, 30, 40, 40, 50, 50, 60, 60, 70, 70, 80]);
    assert_eq!(ints(&a["beat_intensity"]), [1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8]);
    assert_eq!(ints(&a["downbeats"]), [0, 8]);
}

#[test]
fn beat09_tempo_halve_both_phases() {
    let (a, _) = run(json!([{ "op": "tempo_halve", "phase": 0 }]));
    assert_eq!(ints(&a["beats"]), [100, 301, 500, 700]);
    assert_eq!(ints(&a["beat_confidence"]), [10, 30, 50, 70]);
    assert_eq!(ints(&a["downbeats"]), [0, 2]);
    // Phase 1 keeps 200, 400, 600, 800. Downbeat at 100 is nearest to 200 (index 0); downbeat
    // at 500 is equally far from 400 and 600, so the earlier one (index 1) wins.
    let (b, _) = run(json!([{ "op": "tempo_halve", "phase": 1 }]));
    assert_eq!(ints(&b["beats"]), [200, 400, 600, 800]);
    assert_eq!(ints(&b["downbeats"]), [0, 1]);
}

#[test]
fn beat09_shift_downbeat_drops_out_of_range() {
    let (a, _) = run(json!([{ "op": "shift_downbeat", "beats": 3 }]));
    assert_eq!(ints(&a["downbeats"]), [3, 7]);
    let (b, _) = run(json!([{ "op": "shift_downbeat", "beats": 4 }]));
    assert_eq!(ints(&b["downbeats"]), [4]);
    let (c, _) = run(json!([{ "op": "shift_downbeat", "beats": -1 }]));
    assert_eq!(ints(&c["downbeats"]), [3]);
}

#[test]
fn beat09_set_meter_from_bar() {
    let (a, _) = run(json!([{ "op": "set_meter", "meter": 3, "from_bar": 0 }]));
    assert_eq!(ints(&a["downbeats"]), [0, 3, 6]);
    let (b, _) = run(json!([{ "op": "set_meter", "meter": 2, "from_bar": 1 }]));
    assert_eq!(ints(&b["downbeats"]), [0, 4, 6]);
}

#[test]
fn beat09_set_meter_past_the_last_bar_is_a_no_op() {
    // 2^32 and 2^32 + 1 wrap to bars 0 and 1 when narrowed to a 32-bit usize (wasm32).
    for from_bar in [2i64, 1 << 32, (1 << 32) + 1, i64::MAX] {
        let (a, _) = run(json!([{ "op": "set_meter", "meter": 3, "from_bar": from_bar }]));
        assert_eq!(ints(&a["downbeats"]), [0, 4], "from_bar {from_bar}");
    }
}

#[test]
fn beat09_nudge_all_clamps_and_drops_non_increasing() {
    let (a, _) = run(json!([{ "op": "nudge_all", "samples": 25 }]));
    assert_eq!(ints(&a["beats"]), [125, 225, 326, 425, 525, 625, 725, 825]);
    assert_eq!(a["onsets"], json!([[75, 9], [125, 9], [326, 9]]));
    assert_eq!(a["free_regions"], json!([[925, 1025]]));
    // -250 clamps 100 and 200 to 0; the second 0 is not after the first, so it is dropped and
    // the downbeat at index 4 moves to index 3.
    let (b, _) = run(json!([{ "op": "nudge_all", "samples": -250 }]));
    assert_eq!(ints(&b["beats"]), [0, 51, 150, 250, 350, 450, 550]);
    assert_eq!(ints(&b["beat_confidence"]), [10, 30, 40, 50, 60, 70, 80]);
    assert_eq!(ints(&b["downbeats"]), [0, 3]);
    assert_eq!(b["onsets"], json!([[0, 9], [51, 9]]));
}

#[test]
fn beat09_ops_apply_in_order_and_record_the_override() {
    let (a, _) = run(json!([{ "op": "tempo_double" }, { "op": "tempo_halve", "phase": 0 }]));
    assert_eq!(ints(&a["beats"]), ints(&fixture()["beats"]));
    assert_eq!(ints(&a["downbeats"]), [0, 4]);
    assert!(a["override_id"].as_str().unwrap().starts_with("sha256:"));
    assert!(a["id"].as_str().unwrap().starts_with("sha256:"));
    let (b, _) = run(json!([{ "op": "relabel", "section": 0, "label": "chorus" }]));
    assert_eq!(ints(&b["beats"]), ints(&fixture()["beats"]), "structure ops leave the grid alone");
}

#[test]
fn beat09_empty_grid_is_free_play() {
    let mut f = fixture();
    f["beats"] = json!([100]);
    f["beat_confidence"] = json!([10]);
    f["beat_intensity"] = json!([1]);
    f["downbeats"] = json!([0]);
    let ovr = json!({ "schema": "mpe.override/1", "ops": [{ "op": "tempo_halve", "phase": 1 }] });
    let out = apply(&f, &ovr);
    assert!(out.diags.iter().any(|d| d.code == "OVR_EMPTY_GRID"));
    let a = out.value.expect("not rejected");
    assert_eq!(a["beats"], json!([]));
    assert!(a["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "OVR_EMPTY_GRID"));
}

#[test]
fn beat09_tempo_double_after_nudge_keeps_beats_strictly_increasing() {
    let mut f = fixture();
    f["beats"] = json!([11025, 22050, 33075, 44100]);
    f["beat_confidence"] = json!([1, 2, 3, 4]);
    f["beat_intensity"] = json!([5, 6, 7, 8]);
    f["downbeats"] = json!([0, 1, 3]);
    let ovr = json!({ "schema": "mpe.override/1", "ops": [
        { "op": "nudge_all", "samples": -22049 },
        { "op": "tempo_double" },
    ] });
    let a = apply(&f, &ovr).value.expect("not rejected");
    // Nudged: [0, 1, 11026, 22051]. No midpoint fits between 0 and 1.
    assert_eq!(ints(&a["beats"]), [0, 1, 5513, 11026, 16538, 22051]);
    assert_eq!(ints(&a["beat_confidence"]), [1, 2, 2, 3, 3, 4]);
    assert_eq!(ints(&a["beat_intensity"]), [5, 6, 6, 7, 7, 8]);
    // Downbeats follow their beats: old 0 -> 0, old 1 -> 1, old 3 -> 5.
    assert_eq!(ints(&a["downbeats"]), [0, 1, 5]);
}

/// Thirty doublings of two beats 2^40 samples apart would ask for a billion beats; each doubling
/// past `MAX_OVERRIDE_BEATS` is skipped with `OVR_LIMIT`, and the override still applies.
#[test]
fn beat09_tempo_double_stops_at_the_beat_budget() {
    let mut f = fixture();
    f["beats"] = json!([0, 1i64 << 40]);
    f["beat_confidence"] = json!([1, 2]);
    f["beat_intensity"] = json!([1, 2]);
    f["downbeats"] = json!([0]);
    let ops: Vec<Value> = (0..30).map(|_| json!({ "op": "tempo_double" })).collect();
    let ovr = json!({ "schema": "mpe.override/1", "ops": ops });
    let t = std::time::Instant::now();
    let out = apply(&f, &ovr);
    assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    let skipped = out.diags.iter().filter(|d| d.code == "OVR_LIMIT").count();
    let a = out.value.expect("not rejected");
    let n = a["beats"].as_array().unwrap().len();
    assert_eq!(n, (1 << 17) + 1, "17 doublings fit");
    assert!(n <= mpe_beat::overrides::MAX_OVERRIDE_BEATS);
    assert_eq!(skipped, 13);
    let b = ints(&a["beats"]);
    assert!(b.windows(2).all(|w| w[0] < w[1]));
}

/// Downbeats after `tempo_halve`, found the slow way: the nearest kept beat by a full scan,
/// the earlier on ties.
fn halve_reference(beats: &[i64], down: &[i64], phase: usize) -> Vec<i64> {
    let kept: Vec<i64> = beats.iter().copied().skip(phase).step_by(2).collect();
    let mut d: Vec<i64> = down
        .iter()
        .filter_map(|&x| {
            let t = *beats.get(x as usize)?;
            let mut best: Option<(u64, usize)> = None;
            for (j, &k) in kept.iter().enumerate() {
                let dist = k.abs_diff(t);
                if best.is_none_or(|(bd, _)| dist < bd) {
                    best = Some((dist, j));
                }
            }
            best.map(|(_, j)| j as i64)
        })
        .collect();
    d.sort();
    d.dedup();
    d
}

#[test]
fn beat09_tempo_halve_maps_downbeats_like_a_full_scan() {
    let mut seed = 0x2545_f491u32;
    let mut rnd = |m: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % m
    };
    for case in 0..300 {
        let n = 1 + rnd(40) as usize;
        let mut beats = Vec::with_capacity(n);
        let mut t = rnd(1000) as i64;
        for _ in 0..n {
            beats.push(t);
            t += 1 + rnd(if case % 3 == 0 { 3 } else { 900 }) as i64;
        }
        let down: Vec<i64> = (0..n as i64).filter(|_| rnd(3) == 0).collect();
        for phase in 0..2 {
            let art = json!({ "beats": beats, "beat_confidence": [], "beat_intensity": [], "downbeats": down,
                              "onsets": [], "free_regions": [], "diagnostics": [] });
            let ovr = json!({ "schema": "mpe.override/1", "ops": [{ "op": "tempo_halve", "phase": phase }] });
            let out = apply(&art, &ovr).value.unwrap();
            assert_eq!(
                ints(&out["downbeats"]),
                halve_reference(&beats, &down, phase as usize),
                "case {case} phase {phase}"
            );
        }
    }
}

#[test]
fn beat09_halving_many_downbeats_is_quick() {
    // Seventeen doublings and a one-beat meter give 131 073 downbeats; halving used to compare
    // each with every kept beat (about 8.6 billion steps).
    let mut ops = vec![json!({ "op": "tempo_double" }); 17];
    ops.push(json!({ "op": "set_meter", "meter": 1 }));
    ops.push(json!({ "op": "tempo_halve" }));
    let art = json!({ "beats": [0, 1i64 << 40], "beat_confidence": [], "beat_intensity": [], "downbeats": [0],
                      "onsets": [], "free_regions": [], "diagnostics": [] });
    let start = std::time::Instant::now();
    let out = apply(&art, &json!({ "schema": "mpe.override/1", "ops": ops })).value.unwrap();
    assert_eq!(ints(&out["beats"]).len(), 65_537);
    assert_eq!(ints(&out["downbeats"]).len(), 65_537);
    assert!(start.elapsed().as_secs() < 20, "took {:?}", start.elapsed());
}

#[test]
fn beat09_samples_near_the_i64_limits_do_not_overflow() {
    let art = json!({ "beats": [i64::MAX - 1, i64::MAX], "beat_confidence": [], "beat_intensity": [],
                      "downbeats": [0], "onsets": [[i64::MAX, 1]], "free_regions": [[i64::MAX - 5, i64::MAX]],
                      "diagnostics": [] });
    let ops = json!([
        { "op": "tempo_double" },
        { "op": "nudge_all", "samples": i64::MAX },
        { "op": "shift_downbeat", "beats": i64::MAX },
        { "op": "set_meter", "meter": i64::MAX },
        { "op": "tempo_halve" },
        { "op": "nudge_all", "samples": i64::MIN },
    ]);
    let out = apply(&art, &json!({ "schema": "mpe.override/1", "ops": ops }));
    assert!(out.value.is_some());
}

#[test]
fn beat09_downbeats_that_name_no_beat_are_dropped_before_the_ops() {
    // A negative first downbeat: set_meter counted up from it to the beat count, pushing about
    // 3·10^11 indices before anything dropped them.
    let mut art = fixture();
    art["downbeats"] = json!([-1_000_000_000_000i64, 0, 4, 99, 4]);
    let ovr = json!({ "schema": "mpe.override/1", "ops": [{ "op": "set_meter", "meter": 3, "from_bar": 0 }] });
    let out = apply(&art, &ovr).value.unwrap();
    assert_eq!(out["downbeats"], json!([0, 3, 6]));
    // the remaps in tempo_double and tempo_halve index by downbeat too
    for op in ["tempo_double", "tempo_halve"] {
        let mut art = fixture();
        art["downbeats"] = json!([-5, 2, 1i64 << 40]);
        let ovr = json!({ "schema": "mpe.override/1", "ops": [{ "op": op }] });
        let out = apply(&art, &ovr).value.unwrap();
        let n = out["beats"].as_array().unwrap().len() as i64;
        assert!(out["downbeats"].as_array().unwrap().iter().all(|d| (0..n).contains(&d.as_i64().unwrap())), "{op}");
    }
}
