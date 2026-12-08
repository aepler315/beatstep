//! Beat This front end (05 sec 7), replicated from the official `LogMelSpect`: torchaudio's
//! `MelSpectrogram(sample_rate=22050, n_fft=1024, hop_length=441, f_min=30, f_max=11000,
//! n_mels=128, mel_scale="slaney", normalized="frame_length", power=1)` followed by
//! `log1p(1000·x)`. torchaudio defaults: centered frames with reflect padding, periodic Hann
//! window, no filter normalization. 50 frames per second.

use crate::fft::{RealFft, C32};
use mpe_core::dmath;

pub const N_FFT: usize = 1024;
pub const HOP: usize = 441;
pub const N_MELS: usize = 128;
pub const F_MIN: f64 = 30.0;
pub const F_MAX: f64 = 11_000.0;
pub const FPS: usize = 50;

fn hz_to_mel(f: f64) -> f64 {
    // Slaney: linear below 1 kHz, logarithmic above.
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let logstep = dmath::ln(6.4) / 27.0;
    if f >= min_log_hz {
        min_log_mel + dmath::ln(f / min_log_hz) / logstep
    } else {
        f / f_sp
    }
}

fn mel_to_hz(m: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let logstep = dmath::ln(6.4) / 27.0;
    if m >= min_log_mel {
        min_log_hz * dmath::exp(logstep * (m - min_log_mel))
    } else {
        f_sp * m
    }
}

/// Triangular filters `fb[k][m]` for bins `k = 0..=N_FFT/2` (torchaudio `melscale_fbanks`).
pub fn filterbank() -> Vec<[f32; N_MELS]> {
    let n_freqs = N_FFT / 2 + 1;
    let nyq = (mpe_core::SR / 2) as f64; // sample_rate // 2
    let all: Vec<f64> = (0..n_freqs).map(|k| nyq * k as f64 / (n_freqs - 1) as f64).collect();
    let (m0, m1) = (hz_to_mel(F_MIN), hz_to_mel(F_MAX));
    let pts: Vec<f64> = (0..N_MELS + 2).map(|i| mel_to_hz(m0 + (m1 - m0) * i as f64 / (N_MELS + 1) as f64)).collect();
    let mut fb = vec![[0.0f32; N_MELS]; n_freqs];
    for (k, row) in fb.iter_mut().enumerate() {
        for (m, v) in row.iter_mut().enumerate() {
            let down = (all[k] - pts[m]) / (pts[m + 1] - pts[m]);
            let up = (pts[m + 2] - all[k]) / (pts[m + 2] - pts[m + 1]);
            *v = down.min(up).max(0.0) as f32;
        }
    }
    fb
}

/// Log-mel frames `(T, 128)` row-major for mono audio at 22 050 Hz.
pub fn log_mel(pcm: &[f32]) -> (usize, Vec<f32>) {
    let n = pcm.len();
    let t = n / HOP + 1;
    if n == 0 {
        return (0, vec![]);
    }
    let pad = N_FFT / 2;
    // Reflect padding (torch `pad_mode="reflect"`, no edge repeat). Very short inputs reflect
    // as far as they can and then read zero.
    let at = |i: isize| -> f32 {
        let mut j = i;
        let last = n as isize - 1;
        if last <= 0 {
            return if j == 0 { pcm[0] } else { 0.0 };
        }
        for _ in 0..4 {
            if j < 0 {
                j = -j;
            }
            if j > last {
                j = 2 * last - j;
            }
        }
        if (0..=last).contains(&j) {
            pcm[j as usize]
        } else {
            0.0
        }
    };
    let win: Vec<f32> = (0..N_FFT)
        .map(|i| (0.5 - 0.5 * dmath::cos(2.0 * core::f64::consts::PI * i as f64 / N_FFT as f64)) as f32)
        .collect();
    let norm = 1.0 / dmath::sqrtf(N_FFT as f32);
    let fb = filterbank();
    let mut fft = RealFft::new(N_FFT);
    let mut frame = vec![0.0f32; N_FFT];
    let mut spec = vec![C32::default(); N_FFT / 2 + 1];
    let mut mag = vec![0.0f32; N_FFT / 2 + 1];
    let mut out = vec![0.0f32; t * N_MELS];
    for f in 0..t {
        let s0 = (f * HOP) as isize - pad as isize;
        for (i, v) in frame.iter_mut().enumerate() {
            *v = at(s0 + i as isize) * win[i];
        }
        fft.forward(&frame, &mut spec);
        for (k, c) in spec.iter().enumerate() {
            let (re, im) = (c.re * norm, c.im * norm);
            mag[k] = dmath::sqrtf(re * re + im * im);
        }
        let row = &mut out[f * N_MELS..(f + 1) * N_MELS];
        for (m, r) in row.iter_mut().enumerate() {
            let mut s = 0.0f32;
            for (k, &x) in mag.iter().enumerate() {
                s += x * fb[k][m];
            }
            *r = dmath::log1pf(1000.0 * s);
        }
    }
    (t, out)
}
