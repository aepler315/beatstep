//! Front end (07 sec 2) and peaks (07 sec 3).
//!
//! Sums run left to right in f32 over samples and in f64 over frames, as in 05.

use mpe_beat::fft::{RealFft, C32};
use mpe_core::dmath;

/// Half-length of the decimation filter: 63 taps.
pub const HALF_TAPS: i64 = 31;
pub const N_FFT: usize = 1024;
pub const HOP: usize = 256;
/// Kept bins `1..=511` (10.8 Hz to 5.5 kHz at 11 025 Hz).
pub const BIN_LO: usize = 1;
pub const BIN_HI: usize = 511;
pub const N_BINS: usize = N_FFT / 2;
/// Peak neighbourhood.
pub const DT: usize = 10;
pub const DF: usize = 12;
/// Threshold window `[t−64, t+64]` and multiplier.
pub const STAT_HALF: usize = 64;
pub const STAT_K: f64 = 1.5;
/// At most 32 peaks in each block of 43 frames.
pub const BLOCK: usize = 43;
pub const PER_BLOCK: usize = 32;

/// Decimation filter, 05 sec 2.3 with `L/M = 1/2` and 31 taps a side.
pub fn kernel() -> Vec<f32> {
    let fc = 0.92 * 0.5 / 2.0;
    let i0b = mpe_core_i0(8.6);
    (-HALF_TAPS..=HALF_TAPS)
        .map(|k| {
            let x = k as f64 / HALF_TAPS as f64;
            let w = mpe_core_i0(8.6 * dmath::sqrt(1.0 - x * x)) / i0b;
            let a = 2.0 * fc * k as f64;
            let s = if k == 0 { 1.0 } else { dmath::sin(core::f64::consts::PI * a) / (core::f64::consts::PI * a) };
            (2.0 * fc * s * w) as f32
        })
        .collect()
}

/// `I0(z)` with the fixed 31 terms of 05 sec 2.3.
fn mpe_core_i0(z: f64) -> f64 {
    let half = z / 2.0;
    let mut t = 1.0f64;
    let mut sum = 1.0f64;
    for m in 1..=30u32 {
        t = t * half / m as f64;
        sum += t * t;
    }
    sum
}

/// 22 050 Hz → 11 025 Hz: `y[j] = Σ x[i] · h[2j − i]`, `i` ascending.
pub fn decimate(x: &[f32]) -> Vec<f32> {
    let h = kernel();
    let n_out = x.len().div_ceil(2);
    let n = x.len() as i64;
    let mut y = Vec::with_capacity(n_out);
    for j in 0..n_out as i64 {
        let c = 2 * j;
        let lo = (c - HALF_TAPS).max(0);
        let hi = (c + HALF_TAPS).min(n - 1);
        let mut acc = 0.0f32;
        for i in lo..=hi {
            acc += x[i as usize] * h[(c - i + HALF_TAPS) as usize];
        }
        y.push(acc);
    }
    y
}

/// Frames of the decimated signal (centered, as 05 sec 3).
pub fn n_frames(len: usize) -> usize {
    if len == 0 {
        0
    } else {
        (len - 1) / HOP + 1
    }
}

/// `Y(t, f) = ln(1 + 100·|X(t, f)|)`, row-major with `N_BINS` columns (column 0 unused).
pub fn spectrogram(y: &[f32]) -> (usize, Vec<f32>) {
    let nf = n_frames(y.len());
    let win: Vec<f32> = (0..N_FFT)
        .map(|i| (0.5 - 0.5 * dmath::cos(2.0 * core::f64::consts::PI * i as f64 / N_FFT as f64)) as f32)
        .collect();
    let mut fft = RealFft::new(N_FFT);
    let mut frame = vec![0.0f32; N_FFT];
    let mut spec = vec![C32::default(); N_FFT / 2 + 1];
    let mut out = vec![0.0f32; nf * N_BINS];
    let half = (N_FFT / 2) as i64;
    for t in 0..nf {
        let start = (t * HOP) as i64 - half;
        for (i, slot) in frame.iter_mut().enumerate() {
            let s = start + i as i64;
            let v = if s >= 0 && (s as usize) < y.len() { y[s as usize] } else { 0.0 };
            *slot = v * win[i];
        }
        fft.forward(&frame, &mut spec);
        let row = &mut out[t * N_BINS..(t + 1) * N_BINS];
        for f in BIN_LO..=BIN_HI {
            let c = spec[f];
            row[f] = dmath::lnf(1.0 + 100.0 * dmath::sqrtf(c.re * c.re + c.im * c.im));
        }
    }
    (nf, out)
}

/// `a` beats `b` at equal height when it is earlier, then lower.
#[inline]
fn beats(ya: f32, ta: usize, fa: usize, yb: f32, tb: usize, fb: usize) -> bool {
    ya > yb || (ya == yb && (ta, fa) < (tb, fb))
}

/// Peaks `(t, f)` sorted by `t`, then `f` (07 sec 3).
pub fn peaks(nf: usize, y: &[f32]) -> Vec<(u32, u32)> {
    if nf == 0 {
        return Vec::new();
    }
    // mean and standard deviation per frame window
    let mut s1 = vec![0.0f64; nf + 1];
    let mut s2 = vec![0.0f64; nf + 1];
    for t in 0..nf {
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for &v in &y[t * N_BINS + BIN_LO..=t * N_BINS + BIN_HI] {
            a += v as f64;
            b += v as f64 * v as f64;
        }
        s1[t + 1] = s1[t] + a;
        s2[t + 1] = s2[t] + b;
    }
    let nb = (BIN_HI - BIN_LO + 1) as f64;
    let thr: Vec<f32> = (0..nf)
        .map(|t| {
            let lo = t.saturating_sub(STAT_HALF);
            let hi = (t + STAT_HALF).min(nf - 1);
            let n = (hi - lo + 1) as f64 * nb;
            let mu = (s1[hi + 1] - s1[lo]) / n;
            let var = ((s2[hi + 1] - s2[lo]) / n - mu * mu).max(0.0);
            let s = dmath::sqrt(var);
            // a flat window (digital silence) has no peaks: require Y above the mean too
            if s > 0.0 {
                (mu + STAT_K * s) as f32
            } else {
                f32::INFINITY
            }
        })
        .collect();
    // separable maximum: over f, then over t
    let mut rowmax = vec![0.0f32; nf * N_BINS];
    for t in 0..nf {
        let r = &y[t * N_BINS..(t + 1) * N_BINS];
        for f in BIN_LO..=BIN_HI {
            let lo = f.saturating_sub(DF).max(BIN_LO);
            let hi = (f + DF).min(BIN_HI);
            let mut m = r[lo];
            for &v in &r[lo + 1..=hi] {
                if v > m {
                    m = v;
                }
            }
            rowmax[t * N_BINS + f] = m;
        }
    }
    let mut cand: Vec<(f32, u32, u32)> = Vec::new();
    for t in 0..nf {
        let tlo = t.saturating_sub(DT);
        let thi = (t + DT).min(nf - 1);
        for f in BIN_LO..=BIN_HI {
            let v = y[t * N_BINS + f];
            if v < thr[t] {
                continue;
            }
            let mut m = rowmax[tlo * N_BINS + f];
            for tt in tlo + 1..=thi {
                let w = rowmax[tt * N_BINS + f];
                if w > m {
                    m = w;
                }
            }
            if v < m {
                continue;
            }
            // v is the neighbourhood maximum; equal values: earliest, then lowest wins
            let flo = f.saturating_sub(DF).max(BIN_LO);
            let fhi = (f + DF).min(BIN_HI);
            let mut ok = true;
            'n: for tt in tlo..=thi {
                for ff in flo..=fhi {
                    if (tt, ff) != (t, f) && beats(y[tt * N_BINS + ff], tt, ff, v, t, f) {
                        ok = false;
                        break 'n;
                    }
                }
            }
            if ok {
                cand.push((v, t as u32, f as u32));
            }
        }
    }
    // at most PER_BLOCK per block of BLOCK frames: the largest, earliest on ties
    let mut out = Vec::with_capacity(cand.len());
    let mut i = 0;
    while i < cand.len() {
        let b = cand[i].1 as usize / BLOCK;
        let mut j = i;
        while j < cand.len() && cand[j].1 as usize / BLOCK == b {
            j += 1;
        }
        let mut blk: Vec<(f32, u32, u32)> = cand[i..j].to_vec();
        blk.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        blk.truncate(PER_BLOCK);
        let mut keep: Vec<(u32, u32)> = blk.iter().map(|p| (p.1, p.2)).collect();
        keep.sort();
        out.extend(keep);
        i = j;
    }
    out
}
