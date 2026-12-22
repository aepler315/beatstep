//! Downbeats and meter, classic tier (05 sec 8.1 and 8.3).

use crate::frontend::{Features, N_MELS};
use mpe_core::{dmath, HOP};

pub const METERS: [usize; 6] = [2, 3, 4, 5, 6, 7];
pub const KAPPA: f64 = 2.0;
pub const WIN_BEATS: usize = 16;
pub const WIN_HOP: usize = 4;

pub fn log_prior(m: usize) -> f64 {
    match m {
        4 => 0.0,
        3 => -0.3,
        2 | 6 => -0.6,
        _ => -1.0,
    }
}

fn frame_of(sample: i64, nf: usize) -> usize {
    ((sample.max(0) as f64 / HOP as f64 + 0.5) as usize).min(nf.saturating_sub(1))
}

/// z-score over the song (population std); all zero when the std is 0.
pub fn zscore(x: &[f64]) -> Vec<f64> {
    if x.is_empty() {
        return vec![];
    }
    let mut s = 0.0;
    for v in x {
        s += v;
    }
    let mean = s / x.len() as f64;
    let mut q = 0.0;
    for v in x {
        q += (v - mean) * (v - mean);
    }
    let sd = dmath::sqrt(q / x.len() as f64);
    if sd == 0.0 {
        return vec![0.0; x.len()];
    }
    x.iter().map(|v| (v - mean) / sd).collect()
}

/// Beat spans in frames: `[f_i, f_{i+1})`, the last one as long as the one before it.
pub fn spans(beats: &[i64], nf: usize) -> Vec<(usize, usize)> {
    let fr: Vec<usize> = beats.iter().map(|&b| frame_of(b, nf)).collect();
    (0..fr.len())
        .map(|i| {
            let a = fr[i];
            let b = if i + 1 < fr.len() {
                fr[i + 1]
            } else if i > 0 {
                (a + (fr[i] - fr[i - 1])).min(nf)
            } else {
                nf
            };
            (a, b.max(a + 1).min(nf.max(a + 1)))
        })
        .collect()
}

/// Per-beat feature `z_bass + z_chord + ½ z_loud` (05 sec 8.1). `flux_frames` are the
/// beats' onset-envelope peak frames before the onset snap; `bass_i` is read there, because
/// the flux peak leads the snapped beat time by a few frames.
pub fn beat_features(f: &Features, beats: &[i64], flux_frames: &[usize]) -> Vec<f64> {
    let nf = f.n_frames;
    let sp = spans(beats, nf);
    let mut bass = Vec::with_capacity(beats.len());
    let mut chord = Vec::with_capacity(beats.len());
    let mut loud = Vec::with_capacity(beats.len());
    let mut prev_c: Option<[f64; 12]> = None;
    for (i, &(a, b)) in sp.iter().enumerate() {
        let fb = flux_frames.get(i).copied().unwrap_or_else(|| frame_of(beats[i], nf)).min(nf - 1);
        let lo = fb.saturating_sub(2);
        let hi = (fb + 2).min(nf - 1);
        let mut m = 0.0f32;
        for &v in &f.bf[lo..=hi] {
            if v > m {
                m = v;
            }
        }
        bass.push(m as f64);
        let b = b.min(nf);
        let mut c = [0.0f64; 12];
        let mut l = 0.0f64;
        for n in a..b {
            for (k, slot) in c.iter_mut().enumerate() {
                *slot += f.chroma[n][k] as f64;
            }
            let mut s = 0.0f32;
            for &v in &f.logmel[n * N_MELS..(n + 1) * N_MELS] {
                s += v;
            }
            l += s as f64;
        }
        let cnt = (b - a).max(1) as f64;
        for v in c.iter_mut() {
            *v /= cnt;
        }
        loud.push(l / cnt);
        let ch = match prev_c {
            None => 0.0,
            Some(p) => {
                let (mut dot, mut na, mut nb) = (0.0, 0.0, 0.0);
                for k in 0..12 {
                    dot += p[k] * c[k];
                    na += p[k] * p[k];
                    nb += c[k] * c[k];
                }
                if na == 0.0 || nb == 0.0 {
                    0.0
                } else {
                    1.0 - dot / (dmath::sqrt(na) * dmath::sqrt(nb))
                }
            }
        };
        chord.push(ch);
        prev_c = Some(c);
    }
    let (zb, zc, zl) = (zscore(&bass), zscore(&chord), zscore(&loud));
    (0..beats.len()).map(|i| zb[i] + zc[i] + 0.5 * zl[i]).collect()
}

/// Windows of 16 beats, hop 4; a last window is added so the tail is covered.
pub fn windows(n: usize) -> Vec<(usize, usize)> {
    if n <= WIN_BEATS {
        return if n == 0 { vec![] } else { vec![(0, n)] };
    }
    let mut v = Vec::new();
    let mut s = 0;
    while s + WIN_BEATS <= n {
        v.push((s, s + WIN_BEATS));
        s += WIN_HOP;
    }
    if v.last().map(|w| w.1) != Some(n) {
        v.push((n - WIN_BEATS, n));
    }
    v
}

pub fn states() -> Vec<(usize, usize)> {
    METERS.iter().flat_map(|&m| (0..m).map(move |p| (m, p))).collect()
}

fn window_score(feat: &[f64], (s, e): (usize, usize), m: usize, phi: usize) -> f64 {
    let (mut a, mut na, mut b, mut nb) = (0.0, 0usize, 0.0, 0usize);
    for (i, &v) in feat.iter().enumerate().take(e).skip(s) {
        if (i + m - phi % m).is_multiple_of(m) {
            a += v;
            na += 1;
        } else {
            b += v;
            nb += 1;
        }
    }
    if na == 0 || nb == 0 {
        return 0.0;
    }
    a / na as f64 - b / nb as f64
}

/// A gap of more than `SEGMENT_GAP` times the median inter-beat interval (a dropped silent
/// run, a long break) ends the bar grid: each side is decoded on its own, because the bar
/// phase after a gap need not follow from the phase before it (our addition).
pub const SEGMENT_GAP: f64 = 1.5;

pub fn decode_segments(feat: &[f64], beats: &[i64]) -> (Vec<usize>, Vec<usize>) {
    let n = beats.len();
    if n == 0 {
        return (vec![], vec![]);
    }
    let mut ibi: Vec<i64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    ibi.sort();
    let med = if ibi.is_empty() { 0 } else { ibi[(ibi.len() - 1) / 2] } as f64;
    let mut down = Vec::new();
    let mut meter = Vec::with_capacity(n);
    let mut s = 0;
    while s < n {
        let mut e = s + 1;
        while e < n && ((beats[e] - beats[e - 1]) as f64) <= SEGMENT_GAP * med {
            e += 1;
        }
        let (d, m) = decode(&feat[s..e]);
        down.extend(d.into_iter().map(|i| i + s));
        meter.extend(m);
        s = e;
    }
    (down, meter)
}

/// Meter path Viterbi (05 sec 8.3). Returns `(downbeat indices, meter per beat)`.
/// Each beat takes the state of the window whose center is nearest (earliest on ties).
pub fn decode(feat: &[f64]) -> (Vec<usize>, Vec<usize>) {
    let n = feat.len();
    let wins = windows(n);
    if wins.is_empty() {
        return (vec![], vec![]);
    }
    let st = states();
    let k = st.len();
    let mut v: Vec<f64> = st.iter().map(|&(m, p)| window_score(feat, wins[0], m, p) + log_prior(m)).collect();
    let mut back: Vec<Vec<usize>> = vec![(0..k).collect()];
    for &w in wins.iter().skip(1) {
        let mut nv = vec![0.0; k];
        let mut nb = vec![0usize; k];
        for (j, &(m, p)) in st.iter().enumerate() {
            // stay first, then the others in state order
            let mut best = v[j];
            let mut arg = j;
            for (i, &vi) in v.iter().enumerate() {
                if i != j && vi - KAPPA > best {
                    best = vi - KAPPA;
                    arg = i;
                }
            }
            nv[j] = best + window_score(feat, w, m, p) + log_prior(m);
            nb[j] = arg;
        }
        v = nv;
        back.push(nb);
    }
    let mut cur = 0;
    for j in 0..k {
        if v[j] > v[cur] {
            cur = j;
        }
    }
    let mut path = vec![0usize; wins.len()];
    for w in (0..wins.len()).rev() {
        path[w] = cur;
        cur = back[w][cur];
    }
    let centers: Vec<f64> = wins.iter().map(|&(s, e)| (s + e) as f64 / 2.0 - 0.5).collect();
    let mut state: Vec<(usize, usize)> = Vec::with_capacity(n);
    for i in 0..n {
        let mut best = 0;
        for w in 1..wins.len() {
            if (centers[w] - i as f64).abs() < (centers[best] - i as f64).abs() {
                best = w;
            }
        }
        state.push(st[path[best]]);
    }
    nest_check(feat, &mut state);
    let mut down = Vec::new();
    let mut meter = Vec::with_capacity(n);
    for (i, &(m, p)) in state.iter().enumerate() {
        meter.push(m);
        if (i + m - p % m) % m == 0 {
            down.push(i);
        }
    }
    (down, meter)
}

/// Probability that a value from `a` beats one from `b` (ties count half): the
/// Mann–Whitney AUC, robust to the odd outlier beat. 0.5 when either is empty.
fn auc(a: &[f64], b: &[f64]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.5;
    }
    let mut w = 0.0f64;
    for &x in a {
        for &y in b {
            if x > y {
                w += 1.0;
            } else if x == y {
                w += 0.5;
            }
        }
    }
    w / (a.len() * b.len()) as f64
}

/// Nested-meter check (our addition, docs/SPEC-NOTES.md). The window score of 05 sec 8.3
/// cannot tell 4 from 2 or 6 from 3: a 2/4 pulse scores almost as well as 4/4, and the meter
/// prior then decides. Per run of beats with one decoded state: a 4 or 6 whose half-bar beat
/// is not clearly weaker than its downbeat becomes 2 or 3; a 2 or 3 whose downbeats clearly
/// alternate strong and weak becomes 4 or 6, starting on the strong one. "Clearly" means
/// a Mann–Whitney AUC of at least `NEST_AUC` (or at most `1 − NEST_AUC`).
pub const NEST_AUC: f64 = 0.7;

pub fn nest_check(feat: &[f64], state: &mut [(usize, usize)]) {
    let n = state.len();
    let mut s = 0;
    while s < n {
        let mut e = s + 1;
        while e < n && state[e] == state[s] {
            e += 1;
        }
        let (m, p) = state[s];
        let pos = |i: usize| (i + m - p % m) % m;
        if m == 4 || m == 6 {
            let h = m / 2;
            let on: Vec<f64> = (s..e).filter(|&i| pos(i) == 0).map(|i| feat[i]).collect();
            let half: Vec<f64> = (s..e).filter(|&i| pos(i) == h).map(|i| feat[i]).collect();
            if on.len() >= 2 && half.len() >= 2 && auc(&on, &half) < NEST_AUC {
                for slot in state.iter_mut().take(e).skip(s) {
                    *slot = (h, p % h);
                }
            }
        } else if m == 2 || m == 3 {
            // downbeats of the run, alternately assigned to two groups
            let downs: Vec<usize> = (s..e).filter(|&i| pos(i) == 0).collect();
            let even: Vec<f64> = downs.iter().step_by(2).map(|&i| feat[i]).collect();
            let odd: Vec<f64> = downs.iter().skip(1).step_by(2).map(|&i| feat[i]).collect();
            let t = auc(&even, &odd);
            if (t >= NEST_AUC || t <= 1.0 - NEST_AUC) && even.len() >= 2 && odd.len() >= 2 {
                let first = if t > 0.5 {
                    downs[0]
                } else if downs.len() > 1 {
                    downs[1]
                } else {
                    downs[0]
                };
                let mm = 2 * m;
                let pp = first % mm;
                for slot in state.iter_mut().take(e).skip(s) {
                    *slot = (mm, pp);
                }
            }
        }
        s = e;
    }
}
