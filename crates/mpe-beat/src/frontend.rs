//! Front end (05 sec 3) and onset envelope (05 sec 4).
//!
//! Sums over bins and bands are left-to-right loops in f32 (04 sec 2.2). Frames are centered:
//! the signal gets N/2 zeros in front, so frame n is centered on sample n·HOP.

use crate::fft::{RealFft, C32};
use mpe_core::{dmath, HOP, SR};

pub const N_FFT: usize = 2048;
pub const N_BINS: usize = N_FFT / 2 + 1;
pub const N_MELS: usize = 80;
pub const MEL_LO: f64 = 30.0;
pub const MEL_HI: f64 = 11_000.0;
pub const BASS_HZ: f64 = 200.0;
pub const CHROMA_LO: f64 = 55.0;
pub const CHROMA_HI: f64 = 5_000.0;
const HOPU: usize = HOP as usize;

pub fn n_frames(len: usize) -> usize {
    if len == 0 {
        0
    } else {
        (len - 1) / HOPU + 1
    }
}

pub fn hann() -> Vec<f32> {
    (0..N_FFT).map(|i| (0.5 - 0.5 * dmath::cos(2.0 * core::f64::consts::PI * i as f64 / N_FFT as f64)) as f32).collect()
}

pub fn bin_hz(k: usize) -> f64 {
    k as f64 * SR as f64 / N_FFT as f64
}

/// Magnitude spectra frame by frame, calling `f(frame, &mags)`.
pub fn stft_each(x: &[f32], mut f: impl FnMut(usize, &[f32])) {
    let nf = n_frames(x.len());
    let win = hann();
    let mut fft = RealFft::new(N_FFT);
    let mut frame = vec![0.0f32; N_FFT];
    let mut spec = vec![C32::default(); N_BINS];
    let mut mags = vec![0.0f32; N_BINS];
    let half = (N_FFT / 2) as i64;
    for n in 0..nf {
        let start = (n * HOPU) as i64 - half;
        for (i, slot) in frame.iter_mut().enumerate() {
            let s = start + i as i64;
            let v = if s >= 0 && (s as usize) < x.len() { x[s as usize] } else { 0.0 };
            *slot = v * win[i];
        }
        fft.forward(&frame, &mut spec);
        for (m, c) in mags.iter_mut().zip(&spec) {
            *m = dmath::sqrtf(c.re * c.re + c.im * c.im);
        }
        f(n, &mags);
    }
}

fn hz_to_mel(f: f64) -> f64 {
    2595.0 * dmath::log10(1.0 + f / 700.0)
}

fn mel_to_hz(m: f64) -> f64 {
    700.0 * (dmath::pow(10.0, m / 2595.0) - 1.0)
}

/// One triangular band: weights for bins `start..start+w.len()`.
#[derive(Clone, Debug)]
pub struct Band {
    pub start: usize,
    pub w: Vec<f32>,
    pub center_hz: f64,
}

/// 80 HTK-mel triangles, 30 Hz to 11 kHz, peak height 1.
pub fn mel_bank() -> Vec<Band> {
    let lo = hz_to_mel(MEL_LO);
    let hi = hz_to_mel(MEL_HI);
    let pts: Vec<f64> = (0..N_MELS + 2).map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (N_MELS + 1) as f64)).collect();
    (0..N_MELS)
        .map(|b| {
            let (f0, f1, f2) = (pts[b], pts[b + 1], pts[b + 2]);
            let mut start = usize::MAX;
            let mut w = Vec::new();
            for k in 0..N_BINS {
                let f = bin_hz(k);
                let v = if f > f0 && f <= f1 {
                    (f - f0) / (f1 - f0)
                } else if f > f1 && f < f2 {
                    (f2 - f) / (f2 - f1)
                } else {
                    0.0
                };
                if v > 0.0 {
                    if start == usize::MAX {
                        start = k;
                    }
                    // keep a contiguous run
                    while start + w.len() < k {
                        w.push(0.0);
                    }
                    w.push(v as f32);
                }
            }
            if start == usize::MAX {
                start = 0;
            }
            Band { start, w, center_hz: f1 }
        })
        .collect()
}

/// Everything the tracker needs from the spectrum.
pub struct Features {
    pub n_frames: usize,
    /// `L(n, k)` row-major, N_MELS per frame.
    pub logmel: Vec<f32>,
    /// Indices of mel bands with center below 200 Hz.
    pub bass_bands: Vec<usize>,
    /// Spectral flux `SF(n)` (all bands) and bass flux `BF(n)`.
    pub sf: Vec<f32>,
    pub bf: Vec<f32>,
    /// Normalized onset envelope `O(n)`.
    pub onset: Vec<f32>,
    /// Tuning offset in cents.
    pub tuning_cents: f64,
    /// 12-bin chroma per frame, L2-normalized.
    pub chroma: Vec<[f32; 12]>,
}

/// SuperFlux lag in frames.
pub const MU: usize = 2;
/// Local-mean half width for O (±0.25 s).
pub const MEAN_HALF: usize = 21;

pub fn analyze(x: &[f32]) -> Features {
    let bank = mel_bank();
    let nf = n_frames(x.len());
    let mut logmel = vec![0.0f32; nf * N_MELS];
    let k_lo = (CHROMA_LO * N_FFT as f64 / SR as f64) as usize + 1;
    let k_hi = ((CHROMA_HI * N_FFT as f64 / SR as f64) as usize).min(N_BINS - 2);
    // tuning accumulators (f64, frame order then bin order)
    let (mut tc, mut ts) = (0.0f64, 0.0f64);
    stft_each(x, |n, mags| {
        let row = &mut logmel[n * N_MELS..(n + 1) * N_MELS];
        for (b, band) in bank.iter().enumerate() {
            let mut s = 0.0f32;
            for (j, &w) in band.w.iter().enumerate() {
                s += w * mags[band.start + j];
            }
            row[b] = dmath::lnf(1.0 + 1000.0 * s);
        }
        tuning_accumulate(mags, k_lo, k_hi, &mut tc, &mut ts);
    });
    let tuning_cents =
        if tc == 0.0 && ts == 0.0 { 0.0 } else { dmath::atan2(ts, tc) * 100.0 / (2.0 * core::f64::consts::PI) };
    let chroma = chroma_pass(x, tuning_cents, k_lo, k_hi);
    let bass_bands: Vec<usize> =
        bank.iter().enumerate().filter(|(_, b)| b.center_hz < BASS_HZ).map(|(i, _)| i).collect();
    let all: Vec<usize> = (0..N_MELS).collect();
    let sf = flux(&logmel, nf, &all);
    let bf = flux(&logmel, nf, &bass_bands);
    let onset = normalize_onset(&sf);
    Features { n_frames: nf, logmel, bass_bands, sf, bf, onset, tuning_cents, chroma }
}

/// Peaks at least 1 % of the frame maximum vote with their magnitude for their deviation from
/// the 440 Hz grid, as an angle on the 100-cent circle.
fn tuning_accumulate(mags: &[f32], k_lo: usize, k_hi: usize, tc: &mut f64, ts: &mut f64) {
    let mut fmax = 0.0f32;
    for &m in &mags[k_lo..=k_hi] {
        if m > fmax {
            fmax = m;
        }
    }
    if fmax <= 0.0 {
        return;
    }
    let floor = fmax * 0.01;
    for k in k_lo..=k_hi {
        let m = mags[k];
        if m < floor || m <= mags[k - 1] || m < mags[k + 1] {
            continue;
        }
        let (a, b, c) = (mags[k - 1] as f64, m as f64, mags[k + 1] as f64);
        let den = a - 2.0 * b + c;
        let d = if den == 0.0 { 0.0 } else { (0.5 * (a - c) / den).clamp(-0.5, 0.5) };
        let f = (k as f64 + d) * SR as f64 / N_FFT as f64;
        let cents = 1200.0 * dmath::ln(f / 440.0) / core::f64::consts::LN_2;
        let dev = cents - 100.0 * dmath::floor(cents / 100.0 + 0.5); // in [-50, 50)
        let ang = 2.0 * core::f64::consts::PI * dev / 100.0;
        *tc += b * dmath::cos(ang);
        *ts += b * dmath::sin(ang);
    }
}

fn chroma_pass(x: &[f32], tuning: f64, k_lo: usize, k_hi: usize) -> Vec<[f32; 12]> {
    let reff = 440.0 * dmath::pow(2.0, tuning / 1200.0);
    let pc: Vec<usize> = (0..N_BINS)
        .map(|k| {
            if k < k_lo || k > k_hi {
                return usize::MAX;
            }
            let p = 12.0 * dmath::ln(bin_hz(k) / reff) / core::f64::consts::LN_2 + 69.0;
            (dmath::round_half_even(p) as i64).rem_euclid(12) as usize
        })
        .collect();
    let mut out = Vec::with_capacity(n_frames(x.len()));
    stft_each(x, |_, mags| {
        let mut c = [0.0f32; 12];
        for k in k_lo..=k_hi {
            c[pc[k]] += mags[k];
        }
        let mut norm = 0.0f32;
        for v in c.iter_mut() {
            *v = dmath::lnf(1.0 + 1000.0 * *v);
            norm += *v * *v;
        }
        let norm = dmath::sqrtf(norm);
        if norm > 0.0 {
            for v in c.iter_mut() {
                *v /= norm;
            }
        }
        out.push(c);
    });
    out
}

/// `Σ_k max(0, L(n,k) − max(L(n−μ,k−1), L(n−μ,k), L(n−μ,k+1)))` over `bands`.
/// Frames n < μ have no reference frame and get 0. Neighbours outside 0..80 are skipped.
pub fn flux(l: &[f32], nf: usize, bands: &[usize]) -> Vec<f32> {
    let mut out = vec![0.0f32; nf];
    for n in MU..nf {
        let cur = &l[n * N_MELS..(n + 1) * N_MELS];
        let prev = &l[(n - MU) * N_MELS..(n - MU + 1) * N_MELS];
        let mut s = 0.0f32;
        for &k in bands {
            let mut m = prev[k];
            if k > 0 && prev[k - 1] > m {
                m = prev[k - 1];
            }
            if k + 1 < N_MELS && prev[k + 1] > m {
                m = prev[k + 1];
            }
            let d = cur[k] - m;
            if d > 0.0 {
                s += d;
            }
        }
        out[n] = s;
    }
    out
}

/// Mean of `x[lo..=hi]` clipped to the array, summed left to right.
pub fn window_mean(x: &[f32], center: usize, half: usize) -> f32 {
    let lo = center.saturating_sub(half);
    let hi = (center + half).min(x.len() - 1);
    let mut s = 0.0f32;
    for &v in &x[lo..=hi] {
        s += v;
    }
    s / (hi - lo + 1) as f32
}

/// Nearest-rank percentile: element at index round_half_even(q·(n−1)) of the sorted values.
pub fn percentile(x: &[f32], q: f64) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    let mut v = x.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let idx = dmath::round_half_even(q * (v.len() - 1) as f64) as usize;
    v[idx]
}

/// `O(n) = max(0, SF(n) − mean(SF[n−21..n+21])) / P99(SF)`. When fewer than 1% of frames
/// carry flux (a short beat in long silence) P99 is 0, so the scale falls back to the P99 of
/// the positive frames; only an envelope with no flux at all stays zero (SPEC-NOTES 24h).
pub fn normalize_onset(sf: &[f32]) -> Vec<f32> {
    let mut p99 = percentile(sf, 0.99);
    if p99 <= 0.0 {
        let pos: Vec<f32> = sf.iter().copied().filter(|&v| v > 0.0).collect();
        p99 = percentile(&pos, 0.99);
    }
    if p99 <= 0.0 {
        return vec![0.0; sf.len()];
    }
    (0..sf.len())
        .map(|n| {
            let d = sf[n] - window_mean(sf, n, MEAN_HALF);
            if d > 0.0 {
                d / p99
            } else {
                0.0
            }
        })
        .collect()
}

/// Parabolic offset `δ` of a peak at `m`, clamped to ±0.5; 0 at the ends or a flat top.
pub fn parabolic(o: &[f32], m: usize) -> f64 {
    if m == 0 || m + 1 >= o.len() {
        return 0.0;
    }
    let (a, b, c) = (o[m - 1] as f64, o[m] as f64, o[m + 1] as f64);
    let den = a - 2.0 * b + c;
    if den == 0.0 {
        0.0
    } else {
        (0.5 * (a - c) / den).clamp(-0.5, 0.5)
    }
}

#[cfg(test)]
mod sparse_tests {
    use super::*;

    #[test]
    fn flux_in_under_one_percent_of_frames_keeps_its_onsets() {
        let mut sf = vec![0.0f32; 20_000];
        for k in 0..20 {
            sf[100 + 50 * k] = 3.0;
        }
        assert_eq!(percentile(&sf, 0.99), 0.0);
        let o = normalize_onset(&sf);
        assert_eq!(o.iter().filter(|&&v| v > 0.0).count(), 20);
        assert!(o.iter().all(|v| v.is_finite()));
        assert!(normalize_onset(&[0.0; 500]).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn clicks_before_a_long_silence_still_reach_the_onset_envelope() {
        // Twenty clicks half a second apart, then silence to 150 s: fewer than 1 % of frames
        // carry flux, which used to zero the whole envelope.
        let sr = SR as usize;
        let mut x = vec![0.0f32; sr * 150];
        for k in 0..20 {
            let at = sr / 2 + k * sr / 2;
            for j in 0..64 {
                x[at + j] = if j % 2 == 0 { 0.8 } else { -0.8 };
            }
        }
        let f = analyze(&x);
        assert!(f.onset.iter().filter(|&&v| v > 0.0).count() * 100 < f.onset.len());
        assert!(f.onset.iter().filter(|&&v| v > 0.0).count() >= 20);
    }
}
