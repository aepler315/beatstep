//! ALN-03 end to end: tracked beats and analysed structure on both sides, scored against the
//! tier-2.4 truth through bar midpoints.
//! `cargo run --release -p mpe-align --example aln_eval -- [songs] [variants] [artifact dir]`
use mpe_align::{align_version, Side};
use mpe_beat::{analyze_beats, BeatParams};
use mpe_fingerprint::version::features;
use mpe_ingest::CanonicalAudio;

fn ints(v: &serde_json::Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

struct Tracked {
    id: String,
    side: Side,
    f: mpe_fingerprint::version::VersionFeatures,
}

fn tracked(pcm: Vec<f32>, tag: u64) -> Tracked {
    let fr = mpe_beat::frontend::analyze(&pcm);
    let a = CanonicalAudio { pcm, file_sha256: format!("sha256:{tag:064x}") };
    let b = analyze_beats(&a, &BeatParams::default()).value.expect("beats").artifact;
    let s = mpe_structure::analyze_with_features(&fr, &a.pcm, &b, &[]).value.expect("structure");
    let f = features(&fr, &a.pcm, &ints(&b["beats"]), &ints(&b["downbeats"]));
    Tracked { id: b["id"].as_str().unwrap_or("").to_string(), side: Side::from_artifacts(&b, &s).expect("side"), f }
}

/// The bar (of `bars` over `beats`) holding sample `t`.
fn bar_at(beats: &[i64], bars: &[(usize, usize)], t: i64) -> Option<usize> {
    bars.iter().position(|&(s, n)| {
        let a = beats.get(s).copied().unwrap_or(i64::MAX);
        let b = beats
            .get(s + n)
            .copied()
            .unwrap_or(a + (a - beats.get(s.saturating_sub(1)).copied().unwrap_or(a)) * n as i64);
        t >= a && t < b
    })
}

/// Middle of `bar`. A bar with no beat after it ends one beat period per beat on, the period
/// taken from the next beat inside the bar, else the beat before it, else zero for a lone beat:
/// a final bar may hold a single tracked beat (`mpe_structure::bars_from`).
fn mid(beats: &[i64], bar: (usize, usize)) -> i64 {
    let a = beats[bar.0];
    let b = beats.get(bar.0 + bar.1).copied().unwrap_or_else(|| {
        let period = match (beats.get(bar.0 + 1), bar.0.checked_sub(1).and_then(|i| beats.get(i))) {
            (Some(&next), _) => next - a,
            (None, Some(&prev)) => a - prev,
            (None, None) => 0,
        };
        a + period * bar.1 as i64
    });
    (a + b) / 2
}

#[cfg(test)]
mod tests {
    use super::mid;

    #[test]
    fn a_final_bar_of_one_beat_takes_the_period_before_it() {
        assert_eq!(mid(&[0, 11025, 22050, 33075, 44100], (4, 1)), 44100 + 11025 / 2);
        assert_eq!(mid(&[0, 11025, 22050, 33075, 44100], (0, 4)), 22050);
        assert_eq!(mid(&[0, 11025, 22050], (1, 4)), 11025 + 2 * 11025);
        assert_eq!(mid(&[500], (0, 1)), 500);
    }
}

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(8);
    let nv: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(2);
    let out = std::env::args().nth(3);
    if let Some(d) = &out {
        std::fs::create_dir_all(d).unwrap();
    }
    let (mut ok, mut all) = (0usize, 0usize);
    for (i, (seed, form)) in mpe_songgen::corpus(n).into_iter().enumerate() {
        let s = mpe_songgen::render(seed, form);
        let st = tracked(s.pcm.clone(), seed);
        for vs in 1..=nv {
            let l = mpe_songgen::live::live(seed, form, vs + 10 * i as u64);
            let lt = tracked(l.pcm.clone(), 1_000 + seed * 10 + vs);
            let o = align_version(&lt.side, &lt.f, &st.side, &st.f);
            let al = o.value.unwrap();
            if let Some(d) = &out {
                let art = al.to_artifact(&lt.id, &st.id, &o.diags);
                std::fs::write(format!("{d}/version_{seed}_{vs}.json"), serde_json::to_string(&art).unwrap()).unwrap();
                if vs == 1 {
                    let r = mpe_align::align_recording(
                        &s.pcm,
                        &s.truth.beats,
                        &mpe_songgen::variants::speed(&s.pcm, 1.005),
                    );
                    let art = r.value.unwrap().to_artifact(&st.id, &st.id, &r.diags);
                    std::fs::write(format!("{d}/recording_{seed}.json"), serde_json::to_string(&art).unwrap()).unwrap();
                }
            }
            let t = &l.truth;
            // predicted studio bar of every true live bar, through midpoints
            let pred: Vec<Option<usize>> = t
                .bars
                .iter()
                .map(|&bar| {
                    let ta = bar_at(&lt.side.beats, &lt.side.bars, mid(&t.beats, bar))?;
                    let &(_, tb) = al.bar_pairs.iter().find(|p| p.0 == ta as i64)?;
                    if tb < 0 {
                        return None;
                    }
                    let m = mid(&st.side.beats, st.side.bars[tb as usize]);
                    bar_at(&s.truth.beats, &s.truth.bars, m)
                })
                .collect();
            let c = (0..pred.len())
                .filter(|&a| match (pred[a], t.bar_map[a]) {
                    (p, q) if p == q => true,
                    (None, Some(x)) => (0..pred.len()).any(|o| o != a && t.bar_map[o] == Some(x) && pred[o] == Some(x)),
                    _ => false,
                })
                .count();
            ok += c;
            all += pred.len();
            let weak = o.diags.iter().any(|d| d.code == "ALN_WEAK");
            println!(
                "seed {seed} v{vs}: {c}/{} bars, ratio {}, k {} (truth {}), score {}{}",
                pred.len(),
                al.ratio.name(),
                al.transposition,
                -t.transpose,
                al.score,
                if weak { ", weak" } else { "" }
            );
        }
    }
    println!("ALN-03 end to end: bar accuracy {:.3} ({ok}/{all})", ok as f64 / all as f64);
}
