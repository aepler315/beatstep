//! STR-01..07 (spec 15). STR-08 (Harmonix and SALAMI) needs those datasets and is a report,
//! not a gate; see docs/STATUS.md.

mod eval;

use eval::*;
use mpe_songgen::render;
use mpe_structure::{analyze_with_features, bars_from, check, selftest::oracle_beats};
use serde_json::{json, Value};

/// Songs scored by the corpus test. The full tier is 200 songs; the example
/// `str_eval` runs any number.
const CORPUS: usize = 16;

fn codes(diags: &[mpe_core::Diag]) -> Vec<String> {
    diags.iter().map(|d| d.code.clone()).collect()
}

fn analyze(pcm: &[f32], beats: &Value, ops: &[Value]) -> (Value, Vec<String>) {
    let f = mpe_beat::frontend::analyze(pcm);
    let o = analyze_with_features(&f, pcm, beats, ops);
    let c = codes(&o.diags);
    (o.value.expect("structure"), c)
}

#[test]
fn str01_invariants_and_str02_bars_on_the_corpus() {
    for (seed, form) in mpe_songgen::corpus(CORPUS) {
        let song = render(seed, form);
        let t = &song.truth;
        // STR-02: bars from the truth downbeats are the truth bars, exactly
        let (bars, none) = bars_from(t.beats.len(), &t.downbeats.iter().map(|&d| d as i64).collect::<Vec<_>>());
        assert!(!none);
        assert_eq!(bars, t.bars, "seed {seed}");
        let (st, _) = analyze(&song.pcm, &oracle_beats(&song.pcm, t), &[]);
        check(&st).unwrap_or_else(|e| panic!("seed {seed} {form}: {e}"));
        let got: Vec<(usize, usize)> = st["bars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["start_beat"].as_u64().unwrap() as usize, b["meter"].as_u64().unwrap() as usize))
            .collect();
        assert_eq!(got, t.bars, "seed {seed}");
    }
}

#[test]
fn str01_invariants_end_to_end() {
    // with the beat tracker's own beats, whatever they are
    for (seed, form) in mpe_songgen::corpus(3) {
        let r = run(seed, form);
        check(&r.st).unwrap_or_else(|e| panic!("seed {seed} {form}: {e}"));
    }
}

#[test]
fn str02_bars_keep_their_meter_pickup_and_long_spans() {
    // pickup of 2 beats, a 3-beat bar, then a 20-beat gap cut into bars of the previous meter
    let (bars, none) = bars_from(40, &[2, 6, 9, 13, 33]);
    assert!(!none);
    assert_eq!(bars, vec![(2, 4), (6, 3), (9, 4), (13, 4), (17, 4), (21, 4), (25, 4), (29, 4), (33, 7)]);
    // downbeats out of range or repeated are ignored
    assert_eq!(bars_from(8, &[0, 0, 4, 99, -1]).0, vec![(0, 4), (4, 4)]);
}

#[test]
fn str03_04_05_corpus_scores() {
    let mut t = Totals::default();
    for (seed, form) in mpe_songgen::corpus(CORPUS) {
        let r = run_oracle(seed, form);
        println!("{}", score(&r, &mut t));
    }
    let labels = t.labels.iter().sum::<f64>() / t.labels.len() as f64;
    let (fb, fp, fp4, fs) = (f_of(t.bars), f_of(t.phrases), f_of(t.phrases4), f_of(t.sections));
    println!("bars {fb:.3} phrases {fp:.3} (8-bar phrases read as 4+4: {fp4:.3}) sections {fs:.3} labels {labels:.3}");
    // STR-02 and STR-05 gates
    assert_eq!(fb, 1.0);
    assert!(labels >= 0.90, "label pairwise F {labels:.3} < 0.90");
    assert_eq!(t.key_change_ok.0, t.key_change_ok.1, "a transposed chorus lost its label");
    assert!(t.key_change_ok.1 > 0, "the corpus slice has no key change");
    // STR-03 and STR-04 gates are 0.95 and are not met yet (docs/STATUS.md); these floors
    // catch regressions until they are.
    assert!(fp4 >= 0.82, "phrase F {fp4:.3} fell below its floor");
    assert!(fs >= 0.85, "section F {fs:.3} fell below its floor");
}

#[test]
fn str06_short_song_is_one_section() {
    let song = render(3, "AB");
    let mut b = oracle_beats(&song.pcm, &song.truth);
    // keep 6 bars of 4/4 or 3/4
    let keep = 6 * song.truth.meter;
    for k in ["beats", "beat_intensity"] {
        let a: Vec<Value> = b[k].as_array().unwrap()[..keep].to_vec();
        b[k] = Value::Array(a);
    }
    let d: Vec<Value> =
        b["downbeats"].as_array().unwrap().iter().filter(|x| (x.as_u64().unwrap() as usize) < keep).cloned().collect();
    b["downbeats"] = Value::Array(d);
    let (st, c) = analyze(&song.pcm, &b, &[]);
    check(&st).unwrap();
    assert!(c.contains(&"STR_SHORT_SONG".to_string()));
    assert_eq!(st["sections"].as_array().unwrap().len(), 1);
    assert_eq!(st["phrases"], json!([{"start_bar": 0, "bars": 4}, {"start_bar": 4, "bars": 2}]));
}

#[test]
fn str06_no_beats_is_empty_and_short() {
    let pcm = vec![0.0f32; 22050];
    let b = json!({"schema": "mpe.beats/1", "id": "sha256:00", "beats": [], "downbeats": [], "beat_intensity": [], "free_regions": []});
    let (st, c) = analyze(&pcm, &b, &[]);
    check(&st).unwrap();
    assert!(c.contains(&"STR_SHORT_SONG".to_string()));
    assert_eq!(st["sections"], json!([]));
}

#[test]
fn str06_no_downbeats_bars_of_four() {
    let song = render(2, "AABA");
    let mut b = oracle_beats(&song.pcm, &song.truth);
    b["downbeats"] = json!([]);
    let (st, c) = analyze(&song.pcm, &b, &[]);
    check(&st).unwrap();
    assert!(c.contains(&"STR_NO_DOWNBEATS".to_string()));
    for (i, bar) in st["bars"].as_array().unwrap().iter().enumerate() {
        assert_eq!(bar["start_beat"].as_u64().unwrap() as usize, 4 * i);
    }
}

#[test]
fn str06_meter_changes_keep_their_bars() {
    let song = render(1, "ABABCB");
    let mut b = oracle_beats(&song.pcm, &song.truth);
    let n = b["beats"].as_array().unwrap().len();
    // alternate bars of 4 and 3 beats
    let mut d = vec![];
    let mut at = 0;
    let mut i = 0;
    while at < n {
        d.push(at);
        at += if i % 2 == 0 { 4 } else { 3 };
        i += 1;
    }
    b["downbeats"] = json!(d);
    let (st, _) = analyze(&song.pcm, &b, &[]);
    check(&st).unwrap();
    let meters: Vec<u64> = st["bars"].as_array().unwrap().iter().map(|x| x["meter"].as_u64().unwrap()).collect();
    assert_eq!(&meters[..4], &[4, 3, 4, 3]);
    let total: u64 = st["phrases"].as_array().unwrap().iter().map(|p| p["bars"].as_u64().unwrap()).sum();
    assert_eq!(total as usize, meters.len());
}

#[test]
fn str06_through_composed_gets_new_labels() {
    let song = render(5, "ABCDEF");
    let (st, c) = analyze(&song.pcm, &oracle_beats(&song.pcm, &song.truth), &[]);
    check(&st).unwrap();
    let labels: Vec<&str> = st["sections"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    let mut u = labels.clone();
    u.dedup();
    assert_eq!(u.len(), labels.len(), "{labels:?}");
    assert!(c.contains(&"STR_NO_REPETITION".to_string()), "{c:?}");
}

#[test]
fn str07_overrides_apply_and_bad_ops_are_skipped() {
    let song = render(9, "ABACABA");
    let b = oracle_beats(&song.pcm, &song.truth);
    let (base, _) = analyze(&song.pcm, &b, &[]);
    let secs = base["sections"].as_array().unwrap().clone();
    assert!(secs.len() >= 3);
    let s1 = &secs[1];
    let first_len = song.truth.phrases[0].1 as i64;
    let ops = vec![
        // section 1 starts one phrase later
        json!({"op": "move_section_boundary", "section": 1, "bars": first_len}),
        json!({"op": "relabel", "section": 2, "label": "ZZ"}),
        json!({"op": "set_free_play", "section": 0, "value": true}),
        // invalid: no section 99, section 0 has no boundary to move, bad label
        json!({"op": "relabel", "section": 99, "label": "A"}),
        json!({"op": "move_section_boundary", "section": 0, "bars": 4}),
        json!({"op": "relabel", "section": 0, "label": "a1"}),
        json!({"op": "set_free_play", "section": 99, "value": true}),
    ];
    let (st, c) = analyze(&song.pcm, &b, &ops);
    check(&st).unwrap();
    let out = st["sections"].as_array().unwrap();
    assert_eq!(c.iter().filter(|x| *x == "OVR_SKIPPED").count(), 4, "{c:?}");
    if s1["phrases"].as_u64().unwrap() > 1 {
        assert_eq!(out[1]["start_phrase"].as_u64().unwrap(), s1["start_phrase"].as_u64().unwrap() + 1);
        assert_eq!(out[0]["phrases"].as_u64().unwrap(), secs[0]["phrases"].as_u64().unwrap() + 1);
    }
    // a label no other section has: a new letter after the existing ones
    let li = out[2]["label_index"].as_u64().unwrap();
    assert_eq!(out.iter().filter(|s| s["label_index"].as_u64() == Some(li)).count(), 1);
    assert_eq!(out[0]["free_play"], json!(true));
    // relabel to an existing label joins that label
    let (st2, _) = analyze(&song.pcm, &b, &[json!({"op": "relabel", "section": 1, "label": "A"})]);
    assert_eq!(st2["sections"][1]["label"], json!("A"));
}

#[test]
fn structure_is_deterministic() {
    let song = render(4, "ABAB");
    let b = oracle_beats(&song.pcm, &song.truth);
    let (a, _) = analyze(&song.pcm, &b, &[]);
    let (c, _) = analyze(&song.pcm, &b, &[]);
    assert_eq!(a["id"], c["id"]);
    assert_eq!(a["beats_id"], b["id"]);
}

#[test]
fn generator_takes_the_analyzed_structure() {
    // spec 06 feeds 10: a level is generated and verified from a real analysis
    let p = mpe_physics::default_profile();
    let pid = p.id();
    let rules = mpe_gen::TileRules::default_for(&pid);
    for (seed, form) in [(1, "ABABCB"), (7, "AABB"), (10, "IABABCBO")] {
        let song = render(seed, form);
        let beats = oracle_beats(&song.pcm, &song.truth);
        let (st, _) = analyze(&song.pcm, &beats, &[]);
        let (bid, sid) = (beats["id"].as_str().unwrap().to_string(), st["id"].as_str().unwrap().to_string());
        for d in [1u8, 3, 5] {
            let params = mpe_gen::GenParams::with(d, 0);
            let r = mpe_gen::generate(&mpe_gen::GenInput {
                beats: &beats,
                beats_id: &bid,
                structure: &st,
                structure_id: &sid,
                override_id: None,
                physics: &p,
                physics_id: &pid,
                rules: &rules,
                params: &params,
                check_softlocks: true,
                transfer: None,
            });
            let o = r.value.unwrap_or_else(|| panic!("seed {seed} d{d}: {:?}", codes(&r.diags)));
            assert_eq!(o.report["passed"], json!(true), "seed {seed} d{d}");
        }
    }
}

/// More distinct sections than the 702 labels: the extra ones share the label of the most
/// similar kept section, the artifact passes its invariants, and a warning says so
/// (SPEC-NOTES 68c). Past `ZZ` the labels used to repeat with new indices and fail the check.
#[test]
fn more_clusters_than_labels_share_labels_instead_of_failing() {
    use mpe_core::Diagnostics;
    use mpe_structure::{assemble, Model, MAX_LABELS};
    let n = 800;
    let beats: Vec<i64> = (0..4 * n as i64).map(|b| b * 11025).collect();
    let beats_art = json!({"beats": beats, "beat_intensity": vec![500; 4 * n], "free_regions": []});
    // Section n_i is most like section (i - 702): its σ to that section is the highest.
    let sigma: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| {
                    if i == j {
                        1.0
                    } else if i >= MAX_LABELS && j == i - MAX_LABELS {
                        0.9
                    } else {
                        0.1
                    }
                })
                .collect()
        })
        .collect();
    let m = Model {
        bars: (0..n).map(|b| (4 * b, 4)).collect(),
        phrases: (0..n).map(|p| (p, 1)).collect(),
        sections: (0..n).map(|i| (i, 1, i, None)).collect(),
        evidence: vec![0.0; n],
        sigma,
        bar_vectors: vec![],
    };
    let mut diags = Diagnostics::new();
    let art = assemble(&m, &beats_art, 4 * n as i64 * 11025, &mut diags);
    check(&art).unwrap();
    let secs = art["sections"].as_array().unwrap();
    assert_eq!(secs.len(), n);
    let max_index = secs.iter().map(|s| s["label_index"].as_u64().unwrap()).max().unwrap();
    assert_eq!(max_index as usize, MAX_LABELS - 1);
    assert_eq!(secs[701]["label"], json!("ZZ"));
    assert_eq!(secs[702]["label"], secs[0]["label"], "section 702 joins section 0, its closest");
    assert_eq!(secs[799]["label"], secs[97]["label"]);
    let codes: Vec<&str> = diags.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"STR_TOO_MANY_LABELS"), "{codes:?}");
    // Without σ the extra sections join the last label.
    let m2 = Model { sigma: vec![], ..m };
    let mut diags = Diagnostics::new();
    let art = assemble(&m2, &beats_art, 4 * n as i64 * 11025, &mut diags);
    check(&art).unwrap();
    assert_eq!(art["sections"][750]["label"], json!("ZZ"));
}

/// `label_similarity` is the mean σ over each label pair's sections, summed in one pass
/// (SPEC-NOTES 68d): the same values as a scan per label pair, and quick for many labels
/// where that scan took seconds.
#[test]
fn label_similarity_is_the_mean_over_each_label_pair_and_quick_for_many_labels() {
    use mpe_core::{quantize::quantize_permille, Diagnostics};
    use mpe_structure::{assemble, Model};
    let model = |n: usize, labels: usize| {
        let mut x = 99u64;
        let sigma: Vec<Vec<f64>> = (0..n)
            .map(|_| {
                (0..n)
                    .map(|_| {
                        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        (x >> 11) as f64 / (1u64 << 53) as f64
                    })
                    .collect()
            })
            .collect();
        Model {
            bars: (0..n).map(|b| (4 * b, 4)).collect(),
            phrases: (0..n).map(|p| (p, 1)).collect(),
            sections: (0..n).map(|i| (i, 1, i % labels, None)).collect(),
            evidence: vec![0.0; n],
            sigma,
            bar_vectors: vec![],
        }
    };
    let beats_art = |n: usize| {
        let beats: Vec<i64> = (0..4 * n as i64).map(|b| b * 11025).collect();
        json!({"beats": beats, "beat_intensity": vec![500; 4 * n], "free_regions": []})
    };
    // Against the mean taken label pair by label pair.
    let (n, l) = (60, 7);
    let m = model(n, l);
    let art = assemble(&m, &beats_art(n), 4 * n as i64 * 11025, &mut Diagnostics::new());
    let mut d = Diagnostics::new();
    for a in 0..l {
        for b in 0..l {
            let (mut t, mut c) = (0.0, 0);
            for i in 0..n {
                for j in 0..n {
                    if i % l == a && j % l == b {
                        t += m.sigma[i][j];
                        c += 1;
                    }
                }
            }
            let want = quantize_permille((t / c as f64) as f32, 0.0, 1.0, &mut d);
            assert_eq!(art["label_similarity"][a][b], json!(want), "labels {a}, {b}");
        }
    }
    // 3 000 sections in 702 labels: seconds of label-pair scans before, even optimised.
    let (n, l) = (3000, 702);
    let m = model(n, l);
    let t = std::time::Instant::now();
    let art = assemble(&m, &beats_art(n), 4 * n as i64 * 11025, &mut Diagnostics::new());
    let took = t.elapsed();
    check(&art).unwrap();
    assert_eq!(art["label_similarity"].as_array().unwrap().len(), l);
    assert!(took.as_millis() < 1000, "assembling took {took:?}");
}

/// Average linkage as plainly as it can be written: rescan every section pair of every cluster
/// pair after each merge (the clustering before 68e). Means are compared by cross
/// multiplication, so on sums that are exact the comparison is exact and ties go to the
/// smallest first index. The reference the faster clustering must agree with.
fn cluster_by_rescan(sig: &[Vec<f64>], theta: f64) -> Vec<usize> {
    let n = sig.len();
    let mut clusters: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    loop {
        let mut best: Option<(f64, f64, usize, usize)> = None;
        for a in 0..clusters.len() {
            for b in a + 1..clusters.len() {
                let mut t = 0.0;
                for &i in &clusters[a] {
                    for &j in &clusters[b] {
                        t += sig[i][j];
                    }
                }
                let k = (clusters[a].len() * clusters[b].len()) as f64;
                if best.is_none_or(|(bt, bk, _, _)| t * bk > bt * k) {
                    best = Some((t, k, a, b));
                }
            }
        }
        match best {
            Some((t, k, a, b)) if t / k >= theta => {
                let mut moved = clusters.remove(b);
                clusters[a].append(&mut moved);
                clusters[a].sort();
            }
            _ => break,
        }
    }
    clusters.sort_by_key(|c| c[0]);
    let mut out = vec![0usize; n];
    for (ci, c) in clusters.iter().enumerate() {
        for &i in c {
            out[i] = ci;
        }
    }
    out
}

#[test]
#[allow(clippy::needless_range_loop)]
fn clustering_matches_average_linkage_and_is_quick_for_many_similar_sections() {
    use mpe_structure::segment::{cluster, THETA};
    // Seeded matrices: noise, a few repeated parts with noise, and many exact ties. The tie
    // values are multiples of 1/32, so every sum here is exact in f64.
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut rnd = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) as f64 / (1u64 << 53) as f64
    };
    for case in 0..300 {
        let n = 2 + case % 40;
        let parts = 1 + case % 6;
        let mut sig = vec![vec![1.0; n]; n];
        for i in 0..n {
            for j in i + 1..n {
                let v = match case % 3 {
                    0 => 0.5 + 0.5 * rnd(),
                    1 => {
                        let same = i % parts == j % parts;
                        (if same { 0.85 } else { 0.6 }) + 0.15 * rnd() - 0.075
                    }
                    _ => [0.5, 0.75, 0.8125, 0.90625][(rnd() * 4.0) as usize],
                };
                sig[i][j] = v;
                sig[j][i] = v;
            }
        }
        assert_eq!(cluster(&sig, THETA), cluster_by_rescan(&sig, THETA), "case {case}, {n} sections");
    }
    // Every section like every other: the rescan took 6.5 s here on the build machine, the
    // clustering 0.8 s.
    let n = 2000;
    let sig = vec![vec![0.9; n]; n];
    let t = std::time::Instant::now();
    let labels = cluster(&sig, THETA);
    let ms = t.elapsed().as_millis();
    assert!(labels.iter().all(|&l| l == 0));
    assert!(ms < 3000, "clustering {n} alike sections took {ms} ms");
}
