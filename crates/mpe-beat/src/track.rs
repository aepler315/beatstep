//! Classic beat tracker (05 sec 4 onsets, sec 6 beats, sec 6.4 confidence and free regions).

use crate::frontend::{parabolic, window_mean};
use mpe_core::{dmath, HOP, SR};

const HOPF: f64 = HOP as f64;

/// Onset peaks (05 sec 4): local max over ±3 frames (earliest of equal maxima), at least
/// the local mean over ±43 frames plus 0.05, and 3 frames after the previous onset.
/// Returns `(frame, refined sample, O value)`.
pub fn pick_onsets(o: &[f32]) -> Vec<(usize, i64, f32)> {
    let mut out: Vec<(usize, i64, f32)> = Vec::new();
    let n = o.len();
    for i in 0..n {
        let v = o[i];
        if v <= 0.0 {
            continue;
        }
        let lo = i.saturating_sub(3);
        let hi = (i + 3).min(n - 1);
        let mut ok = true;
        for (j, &w) in o.iter().enumerate().take(hi + 1).skip(lo) {
            if (j < i && w >= v) || (j > i && w > v) {
                ok = false;
                break;
            }
        }
        if !ok || v < window_mean(o, i, 43) + 0.05 {
            continue;
        }
        if let Some(&(prev, _, _)) = out.last() {
            if i < prev + 3 {
                continue;
            }
        }
        let d = parabolic(o, i);
        let s = dmath::round_half_even(i as f64 * HOPF + d * HOPF) as i64;
        out.push((i, s.max(0), v));
    }
    out
}

/// Ellis weight α. [design]
pub const ALPHA: f64 = 30.0;

/// Variable-period dynamic programming (05 sec 6.1). `C*` accumulates in f64. Returns beat
/// frames in time order.
pub fn dp_track(o: &[f32], local: &[f64]) -> Vec<usize> {
    let n = o.len();
    if n == 0 {
        return vec![];
    }
    let mut c = vec![0.0f64; n];
    let mut back: Vec<i64> = vec![-1; n];
    for t in 0..n {
        let p = local[t];
        let lo = -dmath::floor(-(t as f64 - 2.0 * p)); // ceil(t − 2P)
        let hi = dmath::floor(t as f64 - p / 2.0);
        let mut best = f64::NEG_INFINITY;
        let mut arg: i64 = -1;
        if hi >= 0.0 {
            let lo = lo.max(0.0) as usize;
            let hi = hi as usize;
            #[allow(clippy::needless_range_loop)] // τ ascending is part of the tie rule
            for tau in lo..=hi.min(t.saturating_sub(1)) {
                let d = (t - tau) as f64;
                let lr = dmath::ln(d / p);
                let v = ALPHA * -(lr * lr) + c[tau];
                if v >= best {
                    best = v;
                    arg = tau as i64;
                }
            }
        }
        c[t] = o[t] as f64 + if arg >= 0 { best } else { 0.0 };
        back[t] = arg;
    }
    // Start from the best C* among the last P(t_end) frames (earliest of equal maxima).
    let span = dmath::round_half_even(local[n - 1]).max(1.0) as usize;
    let from = n.saturating_sub(span);
    let mut start = from;
    for t in from..n {
        if c[t] > c[start] {
            start = t;
        }
    }
    let mut beats = vec![start];
    let mut t = start as i64;
    while back[t as usize] >= 0 {
        t = back[t as usize];
        beats.push(t as usize);
    }
    beats.reverse();
    beats
}

/// Music start and end (05 sec 6.1 drops beats before "the first frame where O exceeds 0.1
/// for one second"; we tightened and mirrored it, docs/SPEC-NOTES.md). A frame starts the
/// music when it is an onset peak with `O ≥ EDGE_O` and at least `EDGE_PEAKS` such peaks
/// (itself included) fall within the next `EDGE_SECONDS`. Under a −20 dB noise floor single
/// noise peaks reach 0.2–0.7, so one crossing of 0.1 is not enough. The end is the same rule
/// run backwards; beats after it are dropped so a noise or reverb tail gets no beats.
pub const EDGE_O: f32 = 0.25;
pub const EDGE_PEAKS: usize = 3;
pub const EDGE_SECONDS: usize = 3;

fn edge_peaks(o: &[f32]) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::new();
    for i in 0..o.len() {
        if o[i] < EDGE_O {
            continue;
        }
        let lo = i.saturating_sub(3);
        let hi = (i + 3).min(o.len() - 1);
        // earliest frame of a flat top wins
        if o[lo..i].iter().all(|&x| x < o[i])
            && o[i + 1..=hi].iter().all(|&x| x <= o[i])
            && v.last().is_none_or(|&p| i >= p + 3)
        {
            v.push(i);
        }
    }
    v
}

pub fn music_start(o: &[f32]) -> Option<usize> {
    let span = EDGE_SECONDS * (SR as usize).div_ceil(HOP as usize);
    let p = edge_peaks(o);
    for (k, &i) in p.iter().enumerate() {
        if p[k..].iter().take_while(|&&j| j < i + span).count() >= EDGE_PEAKS {
            return Some(i);
        }
    }
    None
}

pub fn music_end(o: &[f32]) -> Option<usize> {
    let span = EDGE_SECONDS * (SR as usize).div_ceil(HOP as usize);
    let p = edge_peaks(o);
    for k in (0..p.len()).rev() {
        let i = p[k];
        if p[..=k].iter().rev().take_while(|&&j| j + span > i).count() >= EDGE_PEAKS {
            return Some(i);
        }
    }
    None
}

/// Octave check thresholds (our addition, docs/SPEC-NOTES.md).
pub const HALVE_O: f32 = 0.4;
pub const HALVE_BF: f32 = 0.5;

fn peak(x: &[f32], f: usize) -> f32 {
    let lo = f.saturating_sub(2);
    let hi = (f + 2).min(x.len() - 1);
    let mut m = 0.0f32;
    for &v in &x[lo..=hi] {
        if v > m {
            m = v;
        }
    }
    m
}

fn median_f32(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[(v.len() - 1) / 2]
}

/// Octave check after tracking (our addition): with no evidence beyond the prior, a fast
/// pulse (170–200 BPM) is tracked at half speed. If events halfway between tracked beats are
/// nearly as strong as the beats themselves, both in the full onset envelope `O` and in the
/// bass flux `BF` (which ignores hi-hat eighths), the beat is really twice as fast.
pub fn should_halve(o: &[f32], bf: &[f32], kept: &[usize], period: f64) -> bool {
    if kept.len() < 8 || period / 2.0 < crate::tempo::TAU_MIN as f64 {
        return false;
    }
    let (mut mo, mut bo, mut mb, mut bb) = (vec![], vec![], vec![], vec![]);
    for w in kept.windows(2) {
        let m = (w[0] + w[1]) / 2;
        mo.push(peak(o, m));
        bo.push(peak(o, w[0]));
        mb.push(peak(bf, m));
        bb.push(peak(bf, w[0]));
    }
    let (mo, bo, mb, bb) = (median_f32(mo), median_f32(bo), median_f32(mb), median_f32(bb));
    bo > 0.0 && bb > 0.0 && mo >= HALVE_O * bo && mb >= HALVE_BF * bb
}

/// Onset snap window and hop in samples, search range around the refined time, and the
/// minimum rise (natural-log energy) that counts as an onset.
pub const SNAP_WIN: usize = 64;
pub const SNAP_HOP: i64 = 16;
pub const SNAP_BACK: i64 = 256;
pub const SNAP_FWD: i64 = 1024;
pub const SNAP_MIN_RISE: f64 = 1.386_294_361_119_890_6; // ln 4 (6 dB)
pub const SNAP_LEVEL: f64 = 0.5;
/// The energy window reaches the attack half a window before its center does.
pub const SNAP_OFFSET: f64 = (SNAP_WIN / 2) as f64;

fn energy_ln(x: &[f32], c: i64) -> f64 {
    let h = (SNAP_WIN / 2) as i64;
    let mut sum = 0.0f64;
    for j in (c - h)..(c + h) {
        if j >= 0 && (j as usize) < x.len() {
            let v = x[j as usize] as f64;
            sum += v * v;
        }
    }
    dmath::ln(1e-12 + sum / SNAP_WIN as f64)
}

/// Onset snap (our addition between 05 sec 6.2 and 6.3, documented in docs/SPEC-NOTES.md):
/// the 2048-sample STFT sees an attack before it happens, so the flux peak leads the true
/// onset by 10–30 ms. Near each refined time `r`, find the steepest rise of short-time
/// log energy (64-sample windows, hop 16) and move the beat to where that rise crosses its
/// midpoint. Beats with no rise of at least 6 dB stay where they are.
pub fn snap(x: &[f32], r: f64) -> f64 {
    let r0 = dmath::round_half_even(r) as i64;
    let lo = r0 - SNAP_BACK;
    let hi = r0 + SNAP_FWD;
    let span = 3 * SNAP_HOP; // rise measured over ±48 samples
    let mut best_c = lo;
    let mut best_rise = f64::NEG_INFINITY;
    let mut c = lo;
    while c <= hi {
        let rise = energy_ln(x, c + span) - energy_ln(x, c - span);
        if rise > best_rise {
            best_rise = rise;
            best_c = c;
        }
        c += SNAP_HOP;
    }
    let w = 10 * SNAP_HOP;
    let mut e_lo = f64::INFINITY;
    let mut e_hi = f64::NEG_INFINITY;
    let mut c = best_c - w;
    while c <= best_c + w {
        let e = energy_ln(x, c);
        if c <= best_c && e < e_lo {
            e_lo = e;
        }
        if c >= best_c && e > e_hi {
            e_hi = e;
        }
        c += 4;
    }
    if e_hi - e_lo < SNAP_MIN_RISE {
        return r;
    }
    let target = e_lo + SNAP_LEVEL * (e_hi - e_lo);
    let mut c = best_c - w;
    let mut prev = energy_ln(x, c);
    while c <= best_c + w {
        let e = energy_ln(x, c + 1);
        if prev < target && e >= target {
            return (c + 1) as f64 + SNAP_OFFSET;
        }
        prev = e;
        c += 1;
    }
    r
}

/// Sub-frame refinement (05 sec 6.2): raw time in samples (f64) and the peak frame.
pub fn refine(o: &[f32], t: usize) -> (f64, usize) {
    let lo = t.saturating_sub(2);
    let hi = (t + 2).min(o.len() - 1);
    let mut m = lo;
    for j in lo..=hi {
        if o[j] > o[m] {
            m = j;
        }
    }
    let d = parabolic(o, m);
    (m as f64 * HOPF + d * HOPF, m)
}

/// Smoothing weight λ. [design]
pub const LAMBDA: f64 = 4.0;
/// Inter-beat-interval ratio change that ends a stable run.
pub const RUN_BREAK: f64 = 0.08;

/// Regularization (05 sec 6.3): split into stable runs, solve `(I + λ D₂ᵀD₂) b = r` per run
/// by banded Cholesky in f64, round half-even, enforce strictly increasing.
pub fn regularize(raw: &[f64]) -> Vec<i64> {
    let n = raw.len();
    let mut out = vec![0i64; n];
    let mut a = 0;
    while a < n {
        // Extend the run a..=b while consecutive intervals change by at most RUN_BREAK.
        let mut b = a;
        while b + 1 < n {
            if b > a {
                let i0 = raw[b] - raw[b - 1];
                let i1 = raw[b + 1] - raw[b];
                if i0 <= 0.0 || (i1 / i0 - 1.0).abs() > RUN_BREAK {
                    break;
                }
            }
            b += 1;
        }
        let run = &raw[a..=b];
        let sol = smooth(run);
        for (k, v) in sol.iter().enumerate() {
            out[a + k] = dmath::round_half_even(*v) as i64;
        }
        a = b + 1;
    }
    for i in 0..n {
        if out[i] < 0 {
            out[i] = 0;
        }
        if i > 0 && out[i] <= out[i - 1] {
            out[i] = out[i - 1] + 1;
        }
    }
    out
}

/// Solve `(I + λ D₂ᵀD₂) b = r` for one run. Runs shorter than 3 are returned as is.
pub fn smooth(r: &[f64]) -> Vec<f64> {
    let n = r.len();
    if n < 3 {
        return r.to_vec();
    }
    let base = r[0];
    let rhs: Vec<f64> = r.iter().map(|v| v - base).collect();
    // Band of A = I + λ D2ᵀD2: diagonals d0 (main), d1, d2 (upper).
    let mut d0 = vec![0.0f64; n];
    let mut d1 = vec![0.0f64; n];
    let mut d2 = vec![0.0f64; n];
    for i in 0..n - 2 {
        // row of D2: [1, -2, 1] at columns i, i+1, i+2
        let c = [1.0, -2.0, 1.0];
        for p in 0..3 {
            for q in p..3 {
                let v = LAMBDA * c[p] * c[q];
                match q - p {
                    0 => d0[i + p] += v,
                    1 => d1[i + p] += v,
                    _ => d2[i + p] += v,
                }
            }
        }
    }
    for v in d0.iter_mut() {
        *v += 1.0;
    }
    // Banded Cholesky A = L Lᵀ with L lower, bandwidth 2: l0 diag, l1 sub, l2 subsub.
    let mut l0 = vec![0.0f64; n];
    let mut l1 = vec![0.0f64; n]; // l1[i] = L[i][i-1]
    let mut l2 = vec![0.0f64; n]; // l2[i] = L[i][i-2]
    for i in 0..n {
        if i >= 2 {
            l2[i] = d2[i - 2] / l0[i - 2];
        }
        if i >= 1 {
            let mut s = d1[i - 1];
            if i >= 2 {
                s -= l2[i] * l1[i - 1];
            }
            l1[i] = s / l0[i - 1];
        }
        let mut s = d0[i];
        if i >= 1 {
            s -= l1[i] * l1[i];
        }
        if i >= 2 {
            s -= l2[i] * l2[i];
        }
        l0[i] = dmath::sqrt(s);
    }
    // Forward: L y = rhs
    let mut y = vec![0.0f64; n];
    for i in 0..n {
        let mut s = rhs[i];
        if i >= 1 {
            s -= l1[i] * y[i - 1];
        }
        if i >= 2 {
            s -= l2[i] * y[i - 2];
        }
        y[i] = s / l0[i];
    }
    // Back: Lᵀ x = y
    let mut x = vec![0.0f64; n];
    for i in (0..n).rev() {
        let mut s = y[i];
        if i + 1 < n {
            s -= l1[i + 1] * x[i + 1];
        }
        if i + 2 < n {
            s -= l2[i + 2] * x[i + 2];
        }
        x[i] = s / l0[i];
    }
    x.iter().map(|v| v + base).collect()
}

/// Max of O within ±2 frames of a sample position.
pub fn peak_near(o: &[f32], sample: i64) -> f32 {
    let f = dmath::round_half_even(sample as f64 / HOPF).max(0.0) as usize;
    let lo = f.saturating_sub(2);
    let hi = (f + 2).min(o.len().saturating_sub(1));
    let mut m = 0.0f32;
    for &v in o.iter().take(hi + 1).skip(lo) {
        if v > m {
            m = v;
        }
    }
    m
}

fn median_window(o: &[f32], f: usize, half: usize) -> f32 {
    let lo = f.saturating_sub(half);
    let hi = (f + half).min(o.len() - 1);
    let mut v = o[lo..=hi].to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    v[(v.len() - 1) / 2]
}

/// Confidence (05 sec 6.4) as the ratio before quantization: peak over the local median.
/// A zero median gives +∞ when there is a peak and 0 when there is none.
pub fn confidence_ratio(o: &[f32], beats: &[i64], period: f64) -> Vec<f32> {
    let half = dmath::round_half_even(period).max(1.0) as usize;
    beats
        .iter()
        .map(|&b| {
            let pk = peak_near(o, b);
            let f = dmath::round_half_even(b as f64 / HOPF) as usize;
            let f = f.min(o.len() - 1);
            let med = median_window(o, f, half);
            if med > 0.0 {
                pk / med
            } else if pk > 0.0 {
                f32::INFINITY
            } else {
                0.0
            }
        })
        .collect()
}

/// O below this within ±P/2 of a beat means no musical event supports it.
pub const SILENT_O: f32 = 0.05;

/// Our addition for BEAT-07 ("no beats invented inside silent gaps"): drop runs of 2 or more
/// consecutive beats with no onset energy within half a period. A single unsupported beat
/// (a rest) stays so the grid runs through short breaks.
pub fn drop_silent_runs(o: &[f32], frames: &[usize], period: f64) -> Vec<bool> {
    let half = (period / 2.0) as usize;
    let silent: Vec<bool> = frames
        .iter()
        .map(|&f| {
            let lo = f.saturating_sub(half);
            let hi = (f + half).min(o.len() - 1);
            o[lo..=hi].iter().all(|&v| v < SILENT_O)
        })
        .collect();
    let mut keep = vec![true; frames.len()];
    let mut i = 0;
    while i < silent.len() {
        if silent[i] {
            let mut j = i;
            while j + 1 < silent.len() && silent[j + 1] {
                j += 1;
            }
            if j > i {
                for k in keep.iter_mut().take(j + 1).skip(i) {
                    *k = false;
                }
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    // A beat right next to a dropped run goes too when nothing sounds within ±2 frames of it
    // (the edge of a gap, where a decaying note keeps the ±P/2 test above the floor).
    let quiet = |f: usize| {
        let lo = f.saturating_sub(2);
        let hi = (f + 2).min(o.len() - 1);
        o[lo..=hi].iter().all(|&v| v < SILENT_O)
    };
    let dropped: Vec<bool> = keep.iter().map(|k| !k).collect();
    for i in 0..frames.len() {
        let next_to = (i > 0 && dropped[i - 1]) || (i + 1 < frames.len() && dropped[i + 1]);
        if keep[i] && next_to && quiet(frames[i]) {
            keep[i] = false;
        }
    }
    keep
}

/// Free regions (05 sec 6.4): runs of ≥ 4 consecutive beats with confidence < 150, plus any
/// span over 4 s without beats (including before the first and after the last beat).
/// Overlapping spans merge.
pub fn free_regions(beats: &[i64], conf: &[u16], total: i64, dropped: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let gap = 4 * SR;
    let mut v: Vec<(i64, i64)> = dropped.to_vec();
    let mut i = 0;
    while i < beats.len() {
        if conf[i] < 150 {
            let mut j = i;
            while j + 1 < beats.len() && conf[j + 1] < 150 {
                j += 1;
            }
            if j + 1 - i >= 4 {
                v.push((beats[i], beats[j]));
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    let mut prev = 0i64;
    for &b in beats {
        if b - prev > gap {
            v.push((prev, b));
        }
        prev = b;
    }
    if total - prev > gap {
        v.push((prev, total));
    }
    if beats.is_empty() && total > 0 && total <= gap {
        v.push((0, total));
    }
    v.sort();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (a, b) in v {
        if let Some(last) = merged.last_mut() {
            if a <= last.1 {
                last.1 = last.1.max(b);
                continue;
            }
        }
        merged.push((a, b));
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_keeps_lines() {
        let r: Vec<f64> = (0..20).map(|i| 1000.0 + 11025.0 * i as f64).collect();
        let s = smooth(&r);
        for (a, b) in r.iter().zip(&s) {
            assert!((a - b).abs() < 1e-6, "{a} {b}");
        }
    }

    #[test]
    fn regularize_splits_steps() {
        let mut r: Vec<f64> = (0..10).map(|i| 13230.0 * i as f64).collect();
        let last = *r.last().unwrap();
        r.extend((1..10).map(|i| last + 10177.0 * i as f64));
        let b = regularize(&r);
        for (x, y) in r.iter().zip(&b) {
            assert!((x - *y as f64).abs() <= 1.0, "{x} {y}");
        }
    }
}
