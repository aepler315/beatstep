//! ALN-01..08 (spec 15) on rendered tier-2.2 songs and their tier-2.4 live variants. Version
//! alignment runs on true beats and structure here, so it measures the aligner itself;
//! `examples/aln_eval.rs` reports the same numbers end to end with tracked beats.

use mpe_align::*;
use mpe_fingerprint::version::{features, VersionFeatures};
use mpe_songgen::live::{live, LiveSong};
use mpe_songgen::variants as v;

fn vf(pcm: &[f32], beats: &[i64], downbeats: &[usize]) -> VersionFeatures {
    let d: Vec<i64> = downbeats.iter().map(|&x| x as i64).collect();
    features(&mpe_beat::frontend::analyze(pcm), pcm, beats, &d)
}

struct Studio {
    pcm: Vec<f32>,
    side: Side,
    f: VersionFeatures,
}

fn studio(seed: u64, form: &str) -> Studio {
    let s = mpe_songgen::render(seed, form);
    let t = s.truth;
    let f = vf(&s.pcm, &t.beats, &t.downbeats);
    Studio { side: Side::new(t.beats.clone(), t.bars.clone(), &t.phrases, &t.sections), f, pcm: s.pcm }
}

fn live_side(l: &LiveSong) -> (Side, VersionFeatures) {
    let t = &l.truth;
    let f = vf(&l.pcm, &t.beats, &t.downbeats);
    (Side::new(t.beats.clone(), t.bars.clone(), &t.phrases, &t.sections), f)
}

/// Predicted studio bar for every live bar (first pair wins).
fn predicted(al: &Alignment, n: usize) -> Vec<Option<usize>> {
    let mut p = vec![None; n];
    for &(a, b) in al.bar_pairs.iter().rev() {
        if a >= 0 && (a as usize) < n {
            p[a as usize] = if b >= 0 { Some(b as usize) } else { p[a as usize] };
        }
    }
    p
}

/// Bar accuracy against the edit list: a live bar is right when it maps to its studio bar, or
/// it is a repeat left as a gap while another copy holds that studio bar.
fn bar_correct(pred: &[Option<usize>], truth: &[Option<usize>]) -> usize {
    (0..pred.len())
        .filter(|&a| match (pred[a], truth[a]) {
            (p, t) if p == t => true,
            (None, Some(s)) => (0..pred.len()).any(|o| o != a && truth[o] == Some(s) && pred[o] == Some(s)),
            _ => false,
        })
        .count()
}

const SONGS: usize = 8;
const VARIANTS: u64 = 2;

#[test]
fn aln03_04_05_07_version_alignment() {
    let (mut ok, mut all, mut lab_ok, mut lab_all) = (0usize, 0usize, 0usize, 0usize);
    let mut solos = 0;
    let mut repeats = 0;
    for (i, (seed, form)) in mpe_songgen::corpus(SONGS).into_iter().enumerate() {
        let st = studio(seed, form);
        for vs in 1..=VARIANTS {
            let l = live(seed, form, vs + 10 * i as u64);
            let (side, f) = live_side(&l);
            let o = align_version(&side, &f, &st.side, &st.f);
            assert!(!o.diags.iter().any(|d| d.code == "ALN_WEAK"), "seed {seed} v{vs}: weak");
            let al = o.value.expect("alignment");
            let t = &l.truth;
            let pred = predicted(&al, t.bars.len());
            let c = bar_correct(&pred, &t.bar_map);
            ok += c;
            all += t.bars.len();
            // ALN-04: live-only bars (the solo) are gaps
            let solo: Vec<usize> = (0..t.bars.len()).filter(|&a| t.bar_map[a].is_none()).collect();
            if !solo.is_empty() {
                solos += 1;
                let gaps = solo.iter().filter(|&&a| pred[a].is_none()).count();
                assert!(gaps * 4 >= solo.len() * 3, "seed {seed} v{vs}: solo {} bars, {gaps} gaps", solo.len());
            }
            if t.edits.iter().any(|e| e == "repeat_last_chorus") {
                repeats += 1;
            }
            for (la, lb) in &t.label_map {
                lab_all += 1;
                if al.label_map.iter().any(|(x, y)| x == la && y == lb) {
                    lab_ok += 1;
                }
            }
            eprintln!(
                "seed {seed} {form} v{vs} {:?} k{} t{}: {c}/{} bars, score {} cov {}/{}, ratio {}",
                t.edits,
                al.transposition,
                t.transpose,
                t.bars.len(),
                al.score,
                al.coverage_a,
                al.coverage_b,
                al.ratio.name()
            );
        }
    }
    let acc = ok as f64 / all as f64;
    let lab = lab_ok as f64 / lab_all as f64;
    eprintln!("ALN-03 bar accuracy {acc:.3} ({ok}/{all}); ALN-07 label map {lab:.3} ({lab_ok}/{lab_all}); {solos} solos, {repeats} repeated choruses");
    assert!(acc >= 0.90, "ALN-03 bar accuracy {acc:.3}");
    assert!(lab >= 0.95, "ALN-07 label map {lab:.3}");
    assert!(solos > 0 && repeats > 0, "the corpus exercises ALN-04 and ALN-05");
}

/// A side whose beats run at `twice` (true) or half (false) the true rate, as a tracker at
/// the wrong metrical level would give.
fn rescaled(st: &Studio, twice: bool) -> (Side, VersionFeatures) {
    let s = &st.side;
    let meter = s.bars[0].1;
    let beats: Vec<i64> = if twice {
        let mut b = Vec::new();
        for w in s.beats.windows(2) {
            b.push(w[0]);
            b.push((w[0] + w[1]) / 2);
        }
        b.push(*s.beats.last().unwrap());
        b
    } else {
        s.beats.iter().step_by(2).copied().collect()
    };
    let nbars = (beats.len() / meter).max(1);
    let bars: Vec<(usize, usize)> = (0..nbars).map(|k| (k * meter, meter)).collect();
    // phrases keep their place in time
    let mut phrases = Vec::new();
    let mut at = 0usize;
    let starts: Vec<usize> = (0..s.bars.len()).filter(|&b| s.phrase_start[b]).collect();
    for (pi, &p0) in starts.iter().enumerate() {
        let p1 = starts.get(pi + 1).copied().unwrap_or(s.bars.len());
        let (a, b) = if twice { (2 * p0, 2 * p1) } else { (p0 / 2, p1 / 2) };
        let b = b.min(nbars);
        if b > a && a >= at {
            phrases.push((a, b - a));
            at = b;
        }
    }
    let sections = vec![(0usize, phrases.len(), "A".to_string())];
    let downbeats: Vec<usize> = bars.iter().map(|b| b.0).collect();
    let f = vf(&st.pcm, &beats, &downbeats);
    (Side::new(beats, bars, &phrases, &sections), f)
}

#[test]
fn aln06_half_and_double_tempo() {
    for (i, (seed, form)) in mpe_songgen::corpus(3).into_iter().enumerate() {
        let st = studio(seed, form);
        let l = live(seed, form, 100 + i as u64);
        let (side, f) = live_side(&l);
        for (twice, want) in [(true, Ratio::Half), (false, Ratio::Double)] {
            let (b, fb) = rescaled(&st, twice);
            let al = align_version(&side, &f, &b, &fb).value.unwrap();
            eprintln!("seed {seed} twice {twice}: ratio {} score {} cov {}", al.ratio.name(), al.score, al.coverage_a);
            assert_eq!(al.ratio, want, "seed {seed}: B at {} the rate", if twice { "twice" } else { "half" });
        }
        let al = align_version(&side, &f, &st.side, &st.f).value.unwrap();
        assert_eq!(al.ratio, Ratio::One, "seed {seed}: same rate");
    }
}

/// Bars of 4 beats, 2 s each, with plain features: enough to size the alignment.
fn long_side(bars: usize) -> (Side, VersionFeatures) {
    let n = bars * 4;
    let beats: Vec<i64> = (0..n as i64).map(|i| i * 11_025).collect();
    let bar: Vec<(usize, usize)> = (0..bars).map(|k| (k * 4, 4)).collect();
    let f = VersionFeatures {
        chroma: (0..n).map(|i| std::array::from_fn(|c| ((i + c) % 12 * 20) as u8)).collect(),
        timbre: vec![[0; mpe_fingerprint::version::N_MFCC]; n],
        energy: vec![128; n],
        rhythm: vec![[0; mpe_fingerprint::version::N_RHYTHM]; n],
        bars: bar.clone(),
    };
    (Side::new(beats, bar, &[], &[]), f)
}

#[test]
fn aln09_long_recordings_are_refused_before_the_matrices_are_built() {
    // Two 3-hour recordings at 120 BPM in 4/4: 5 400 bars each. 1:1 alone needed about 29 M
    // cells (some 850 MB) and 2:1 twice that, before any check.
    let (a, fa) = long_side(5400);
    let (b, fb) = long_side(5400);
    let t = std::time::Instant::now();
    let o = align_version(&a, &fa, &b, &fb);
    assert!(o.value.is_none());
    assert!(o.diags.iter().any(|d| d.code == "ALN_TOO_LONG"), "{:?}", o.diags);
    assert!(t.elapsed().as_secs() < 5, "refused only after {:?}", t.elapsed());
    const { assert!(5401 * 5401 > MAX_ALIGN_CELLS) };
}

#[test]
fn aln09_2_to_1_is_skipped_when_only_it_is_over_budget() {
    let (seed, form) = mpe_songgen::corpus(1)[0];
    let st = studio(seed, form);
    let l = live(seed, form, 100);
    let (side, f) = live_side(&l);
    let (na, nb) = (side.bars.len(), st.side.bars.len());
    // 1:1 and 1:2 fit, 2:1 (B split in half) does not
    let budget = (na + 1) * (nb + 1);
    assert!((na + 1) * (2 * nb + 1) > budget);
    let o = align_version_within(&side, &f, &st.side, &st.f, budget);
    let al = o.value.expect("1:1 fits");
    assert_eq!(al.ratio, Ratio::One);
    assert!(o.diags.iter().any(|d| d.code == "ALN_RATIO_SKIPPED"), "{:?}", o.diags);
    let full = align_version(&side, &f, &st.side, &st.f);
    assert!(!full.diags.iter().any(|d| d.code == "ALN_RATIO_SKIPPED"));
    assert_eq!(full.value.unwrap().bar_pairs, al.bar_pairs, "the same pick when 2:1 loses anyway");
    // and 1:1 itself over budget is refused
    let o = align_version_within(&side, &f, &st.side, &st.f, budget - 1);
    assert!(o.value.is_none() && o.diags.iter().any(|d| d.code == "ALN_TOO_LONG"));
}

#[test]
fn aln08_unrelated_songs_are_weak_but_emitted() {
    let songs = mpe_songgen::corpus(8);
    for k in 0..4 {
        let (sa, fa_) = songs[k];
        let (sb, fb_) = songs[k + 4];
        let l = live(sa, fa_, 7);
        let (side, f) = live_side(&l);
        let st = studio(sb, fb_);
        let o = align_version(&side, &f, &st.side, &st.f);
        let al = o.value.expect("an alignment is always emitted");
        eprintln!("unrelated {sa} vs {sb}: score {} cov {}/{}", al.score, al.coverage_a, al.coverage_b);
        assert!(o.diags.iter().any(|d| d.code == "ALN_WEAK"), "{sa} vs {sb}: no ALN_WEAK");
        let art = al.to_artifact("sha256:a", "sha256:b", &o.diags);
        assert_eq!(art["schema"], "mpe.alignment/1");
        assert!(art["id"].is_string());
    }
}

/// Error of the map at every A beat, in ms, against `truth` (A sample to B sample).
fn errors(al: &Alignment, beats: &[i64], truth: &dyn Fn(i64) -> f64, nb: usize) -> Vec<f64> {
    beats
        .iter()
        .filter(|&&s| truth(s) >= 0.0 && truth(s) < nb as f64)
        .map(|&s| (al.a_to_b(s).expect("anchors") as f64 - truth(s)).abs() / 22.05)
        .collect()
}

fn p95(mut e: Vec<f64>) -> f64 {
    e.sort_by(|a, b| a.total_cmp(b));
    e[((e.len() - 1) as f64 * 0.95).round() as usize]
}

/// An encode, its audio and its true map from source sample to encode sample.
type Case = (String, Vec<f32>, Box<dyn Fn(i64) -> f64>);

#[test]
fn aln01_recording_alignment() {
    let mut all = Vec::new();
    for (i, (seed, form)) in mpe_songgen::corpus(4).into_iter().enumerate() {
        let s = mpe_songgen::render(seed, form);
        let x = &s.pcm;
        let beats = &s.truth.beats;
        let sh = 1_000 + 7_777 * i as i64;
        let ing = |y: &[f32], r: u32| mpe_ingest::resample::resample(y, r);
        let cases: Vec<Case> = vec![
            ("gain-6".into(), v::gain_db(&v::shift(x, sh), -6.0), Box::new(move |s| (s + sh) as f64)),
            ("44k".into(), ing(&v::at_rate(&v::shift(x, sh), 44_100), 44_100), Box::new(move |s| (s + sh) as f64)),
            ("48k".into(), ing(&v::at_rate(&v::shift(x, -sh), 48_000), 48_000), Box::new(move |s| (s - sh) as f64)),
            ("speed+0.05%".into(), v::speed(x, 1.0005), Box::new(|s| s as f64 / 1.0005)),
            ("speed-0.5%".into(), v::speed(x, 0.995), Box::new(|s| s as f64 / 0.995)),
            ("speed+2%".into(), v::speed(x, 1.02), Box::new(|s| s as f64 / 1.02)),
        ];
        for (name, y, truth) in cases {
            let o = align_recording(x, beats, &y);
            let al = o.value.unwrap();
            assert!(!o.diags.iter().any(|d| d.code == "ALN_WEAK"), "{name} song {i}: weak");
            let e = errors(&al, beats, &*truth, y.len());
            eprintln!(
                "song {i} {name}: p95 {:.2} ms, max {:.2} ms",
                p95(e.clone()),
                e.iter().fold(0.0f64, |m, v| m.max(*v))
            );
            all.extend(e);
        }
    }
    let q = p95(all);
    eprintln!("ALN-01 time-map error p95 {q:.2} ms");
    assert!(q <= 5.0, "ALN-01 p95 {q:.2} ms");
}

/// A 0.1 % speed wobble: output sample `j` reads input position `j + A·sin(2πj/P)`, with
/// `A = 0.001·P/2π`, so the local speed swings between 0.999 and 1.001.
fn wobble(x: &[f32], period_s: f64) -> (Vec<f32>, f64) {
    let p = period_s * 22_050.0;
    let amp = 0.001 * p / std::f64::consts::TAU;
    let n = x.len() - amp as usize - 2;
    let y = (0..n)
        .map(|j| {
            let pos = j as f64 + amp * mpe_core::dmath::sin(std::f64::consts::TAU * j as f64 / p);
            let i = mpe_core::dmath::floor(pos) as usize;
            let f = (pos - i as f64) as f32;
            if i + 1 < x.len() {
                x[i] * (1.0 - f) + x[i + 1] * f
            } else {
                0.0
            }
        })
        .collect();
    (y, amp)
}

#[test]
fn aln02_nonlinear_drift() {
    for (seed, form) in mpe_songgen::corpus(2) {
        let s = mpe_songgen::render(seed, form);
        let (y, amp) = wobble(&s.pcm, 100.0);
        let p = 100.0 * 22_050.0;
        // invert pos(j) = s by Newton steps
        let truth = move |s: i64| {
            let mut j = s as f64;
            for _ in 0..6 {
                let th = std::f64::consts::TAU * j / p;
                let g = j + amp * mpe_core::dmath::sin(th) - s as f64;
                j -= g / (1.0 + amp * std::f64::consts::TAU / p * mpe_core::dmath::cos(th));
            }
            j
        };
        let o = align_recording(&s.pcm, &s.truth.beats, &y);
        assert!(o.diags.iter().any(|d| d.code == "ALN_NONLINEAR_DRIFT"), "seed {seed}: drift not flagged");
        let al = o.value.unwrap();
        let e = errors(&al, &s.truth.beats, &truth, y.len());
        let mx = e.iter().fold(0.0f64, |m, v| m.max(*v));
        eprintln!("ALN-02 seed {seed}: p95 {:.2} ms, max {mx:.2} ms", p95(e.clone()));
        assert!(p95(e) <= 10.0);
    }
}

/// `refine_on_excerpt` sizes its envelope buffer from the print's frame count; a print built
/// by hand with a frame count no song has comes back unrefined instead of allocating it.
#[test]
fn refine_on_excerpt_refuses_out_of_bounds_prints() {
    let x = mpe_songgen::render(1, "IVCO").pcm;
    let q = mpe_fingerprint::Query::new(&x[..x.len().min(10 * 22_050)], None);
    for (frames, windows) in [(u32::MAX, vec![(0, 517), (600, 1_117)]), (2_000, vec![(1_500, 2_017), (0, 517)])] {
        let onset = vec![1u8; windows.iter().map(|&(a, b): &(u32, u32)| (b - a) as usize * 2).sum()];
        let p = mpe_fingerprint::Print { frames, windows, onset, ..Default::default() };
        let r = refine_on_excerpt(&p, &q, 1.02, 0.0);
        assert!(r.diags.iter().any(|d| d.code == "ALN_WEAK"), "{frames}: {:?}", r.diags);
        assert_eq!(r.value.unwrap(), ExcerptFit { a: 1.02, c: 0.0, anchors: Vec::new() });
    }
}
