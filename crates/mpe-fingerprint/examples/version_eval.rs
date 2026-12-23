//! FP-07 report: studio songs against synthetic live variants (tier 2.4) and other songs.
//! `cargo run --release -p mpe-fingerprint --example version_eval -- [songs] [variants]`
use mpe_beat::{analyze_beats, BeatParams};
use mpe_fingerprint::version::*;
use mpe_ingest::CanonicalAudio;

fn ints(v: &serde_json::Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

fn feats(pcm: Vec<f32>, tag: u64, oracle: Option<(&[i64], &[usize])>) -> VersionFeatures {
    let f = mpe_beat::frontend::analyze(&pcm);
    if let Some((b, d)) = oracle {
        let d: Vec<i64> = d.iter().map(|&x| x as i64).collect();
        return features(&f, &pcm, b, &d);
    }
    let a = CanonicalAudio { pcm, file_sha256: format!("sha256:{tag:064x}") };
    let b = analyze_beats(&a, &BeatParams::default()).value.expect("beats").artifact;
    features(&f, &a.pcm, &ints(&b["beats"]), &ints(&b["downbeats"]))
}

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(8);
    let nv: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(2);
    let oracle = std::env::args().any(|a| a == "--oracle");
    let corpus = mpe_songgen::corpus(n);
    let studio: Vec<VersionFeatures> = corpus
        .iter()
        .map(|&(s, f)| {
            let x = mpe_songgen::render(s, f);
            let o = oracle.then_some((&x.truth.beats[..], &x.truth.downbeats[..]));
            feats(x.pcm.clone(), s, o)
        })
        .collect();
    let mut live: Vec<(usize, u64, VersionFeatures, i32)> = Vec::new();
    for (i, &(s, f)) in corpus.iter().enumerate() {
        for v in 1..=nv {
            let l = mpe_songgen::live::live(s, f, v);
            let t = l.truth.transpose;
            let o = oracle.then_some((&l.truth.beats[..], &l.truth.downbeats[..]));
            live.push((i, v, feats(l.pcm.clone(), s * 1000 + v, o), t));
        }
    }
    let sweep = std::env::args().any(|a| a == "--sweep");
    let mut grid = vec![DEFAULT];
    if sweep {
        for &beat_level in &[false, true] {
            let embeds: &[usize] = if beat_level { &[8, 12, 16] } else { &[2, 3, 4] };
            for &embed in embeds {
                for &d_max in &[0.5, 0.6, 0.7, 9.0] {
                    for &w_rhythm in &[0.25, 0.5] {
                        for &nn_share in &[0.1, 0.2] {
                            grid.push(VersionParams { d_max, w_rhythm, nn_share, embed, beat_level, ..DEFAULT });
                        }
                    }
                }
            }
        }
    }
    let mut table = Vec::new();
    for p in &grid {
        let mut pos = Vec::new();
        let mut neg = Vec::new();
        for (i, sx) in studio.iter().enumerate() {
            for (j, _, lf, _) in &live {
                let r = version_score_with(sx, lf, p);
                if *j == i {
                    pos.push(r.score)
                } else {
                    neg.push(r.score)
                }
            }
        }
        neg.sort_by(|a, b| b.total_cmp(a));
        pos.sort_by(|a, b| a.total_cmp(b));
        // the best threshold for this setting: fewest errors, recall first
        let mut best = (0usize, 0.0f64, 0.0, 0.0);
        for k in 0..100 {
            let th = k as f64 / 100.0;
            let tp = pos.iter().filter(|&&v| v >= th).count();
            let fp = neg.iter().filter(|&&v| v >= th).count();
            let prec = tp as f64 / (tp + fp).max(1) as f64;
            if prec >= 0.95 && tp > best.0 {
                best = (tp, th, prec, tp as f64 / pos.len() as f64);
            }
        }
        table.push((best.3, best.1, best.2, *p));
    }
    table.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (rec, th, prec, p) in table.iter().take(if sweep { 12 } else { 1 }) {
        println!(
            "recall {rec:.3} at threshold {th:.2} (precision {prec:.3}): d_max {} w_timbre {} w_rhythm {} nn {} embed {} beats {}",
            p.d_max, p.w_timbre, p.w_rhythm, p.nn_share, p.embed, p.beat_level
        );
    }
    if sweep {
        return;
    }
    let params = DEFAULT;
    let (mut tp, mut fp, mut fn_, mut tn) = (0, 0, 0, 0);
    let mut pos = Vec::new();
    let mut neg = Vec::new();
    let mut oti_ok = 0;
    for (i, sx) in studio.iter().enumerate() {
        for (j, v, lf, t) in &live {
            let r = version_score_with(sx, lf, &params);
            if sweep {
                continue;
            }
            if *j == i {
                pos.push(r.score);
                if r.oti == *t {
                    oti_ok += 1;
                }
                println!("song {i} live {v}: score {:.3} oti {} (truth {t})", r.score, r.oti);
                if r.is_version {
                    tp += 1
                } else {
                    fn_ += 1
                }
            } else {
                neg.push(r.score);
                if r.is_version {
                    fp += 1
                } else {
                    tn += 1
                }
            }
        }
    }
    neg.sort_by(|a, b| b.total_cmp(a));
    pos.sort_by(|a, b| a.total_cmp(b));
    println!("positives: min {:.3} median {:.3}", pos[0], pos[pos.len() / 2]);
    println!("positives sorted: {:?}", pos.iter().map(|v| (v * 100.0).round() / 100.0).collect::<Vec<_>>());
    println!("negatives top 15: {:?}", neg.iter().take(15).map(|v| (v * 100.0).round() / 100.0).collect::<Vec<_>>());
    println!("negatives: max {:.3}, top 5 {:?}", neg[0], &neg[..5.min(neg.len())]);
    let prec = tp as f64 / (tp + fp).max(1) as f64;
    let rec = tp as f64 / (tp + fn_).max(1) as f64;
    println!(
        "precision {prec:.3} recall {rec:.3} (tp {tp} fp {fp} fn {fn_} tn {tn}); OTI right {oti_ok}/{}",
        pos.len()
    );
}
