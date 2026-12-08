//! Bar-synchronous features (06 sec 2).

use mpe_beat::frontend::{Features, N_MELS};
use mpe_beat::meter::{spans, zscore};
use mpe_core::{dmath, HOP};

pub const W_CHROMA: f64 = 1.0;
pub const W_TIMBRE: f64 = 0.8;
pub const W_RHYTHM: f64 = 0.6;
pub const W_ENERGY: f64 = 0.4;
pub const N_TIMBRE: usize = 20;
pub const N_RHYTHM: usize = 8;
/// Vector layout: chroma 0..12, timbre 12..32, rhythm 32..40, energy 40.
pub const DIM: usize = 12 + N_TIMBRE + N_RHYTHM + 1;
pub const CHROMA: core::ops::Range<usize> = 0..12;

fn frame_of(sample: i64, nf: usize) -> usize {
    ((sample.max(0) as f64 / HOP as f64 + 0.5) as usize).min(nf)
}

fn l2(v: &mut [f64]) {
    let mut s = 0.0;
    for x in v.iter() {
        s += x * x;
    }
    let n = dmath::sqrt(s);
    if n > 0.0 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
}

/// DCT-II basis `cos(π·m·(2k+1)/(2·80))` for m = 1..=20.
fn dct_table() -> Vec<f64> {
    let mut t = Vec::with_capacity(N_TIMBRE * N_MELS);
    for m in 1..=N_TIMBRE {
        for k in 0..N_MELS {
            t.push(dmath::cos(core::f64::consts::PI * m as f64 * (2 * k + 1) as f64 / (2.0 * N_MELS as f64)));
        }
    }
    t
}

/// Sample span `[a, b)` of each bar. Bars are `(start_beat, meter)`; the last bar ends one
/// inter-beat interval after its last beat, clipped to the audio.
pub fn bar_samples(bars: &[(usize, usize)], beats: &[i64], total: i64) -> Vec<(i64, i64)> {
    let n = beats.len();
    bars.iter()
        .enumerate()
        .map(|(k, &(sb, _))| {
            let a = beats[sb];
            let b = match bars.get(k + 1) {
                Some(&(nb, _)) => beats[nb],
                None => {
                    let ibi = if n >= 2 { beats[n - 1] - beats[n - 2] } else { total - beats[n - 1] };
                    (beats[n - 1] + ibi).min(total)
                }
            };
            (a.clamp(0, total), b.clamp(a.clamp(0, total), total))
        })
        .collect()
}

/// The bar vectors `v_k` of 06 sec 2.
pub fn bar_vectors(f: &Features, pcm: &[f32], beats: &[i64], bars: &[(usize, usize)]) -> Vec<[f64; DIM]> {
    let k = bars.len();
    let nf = f.n_frames;
    let total = pcm.len() as i64;
    let samples = bar_samples(bars, beats, total);
    let beat_spans = spans(beats, nf);
    let table = dct_table();
    let mut chroma = vec![[0.0f64; 12]; k];
    let mut timbre = vec![[0.0f64; N_TIMBRE]; k];
    let mut rhythm = vec![[0.0f64; N_RHYTHM]; k];
    let mut energy = vec![0.0f64; k];
    for (i, &(a, b)) in samples.iter().enumerate() {
        let (fa, fb) = (frame_of(a, nf), frame_of(b, nf).max(frame_of(a, nf) + 1).min(nf.max(1)));
        let fa = fa.min(fb.saturating_sub(1));
        let cnt = (fb - fa).max(1) as f64;
        // chroma: mean frame chroma, L2
        let mut c = [0.0f64; 12];
        let mut mel = [0.0f64; N_MELS];
        for n in fa..fb.min(f.chroma.len()) {
            for (j, v) in f.chroma[n].iter().enumerate() {
                c[j] += *v as f64;
            }
            for (j, v) in f.logmel[n * N_MELS..(n + 1) * N_MELS].iter().enumerate() {
                mel[j] += *v as f64;
            }
        }
        // chroma without its DC: the mean over the 12 bins is removed bar by bar, which keeps
        // the vector rotation-equivariant for the key-change match
        let mut mc = 0.0;
        for v in c.iter() {
            mc += v / cnt;
        }
        for v in c.iter_mut() {
            *v = *v / cnt - mc / 12.0;
        }
        l2(&mut c);
        chroma[i] = c;
        for v in mel.iter_mut() {
            *v /= cnt;
        }
        for m in 0..N_TIMBRE {
            let mut s = 0.0;
            for (j, &l) in mel.iter().enumerate() {
                s += l * table[m * N_MELS + j];
            }
            timbre[i][m] = s;
        }
        // rhythm: O at 8 positions in each beat, averaged over the bar's beats
        let (sb, meter) = bars[i];
        let end = bars.get(i + 1).map(|b| b.0).unwrap_or(beats.len()).min(sb + meter.max(1)).max(sb + 1);
        let mut r = [0.0f64; N_RHYTHM];
        let mut nb = 0.0;
        for &(ba, bb) in beat_spans.iter().take(end.min(beat_spans.len())).skip(sb) {
            let len = (bb - ba) as f64;
            for (p, slot) in r.iter_mut().enumerate() {
                let pos = ba as f64 + p as f64 * len / N_RHYTHM as f64;
                let i0 = (pos as usize).min(f.onset.len().saturating_sub(1));
                let i1 = (i0 + 1).min(f.onset.len().saturating_sub(1));
                let t = pos - i0 as f64;
                let o0 = f.onset.get(i0).copied().unwrap_or(0.0) as f64;
                let o1 = f.onset.get(i1).copied().unwrap_or(0.0) as f64;
                *slot += o0 + (o1 - o0) * t;
            }
            nb += 1.0;
        }
        if nb > 0.0 {
            for v in r.iter_mut() {
                *v /= nb;
            }
        }
        l2(&mut r);
        rhythm[i] = r;
        // energy: RMS dB over the bar
        let mut s = 0.0f64;
        for &x in &pcm[a as usize..b as usize] {
            s += x as f64 * x as f64;
        }
        let mean = if b > a { s / (b - a) as f64 } else { 0.0 };
        energy[i] = 10.0 * dmath::log10(mean + 1e-10);
    }
    // z-score timbre per coefficient and energy over the song
    for m in 0..N_TIMBRE {
        let col: Vec<f64> = timbre.iter().map(|t| t[m]).collect();
        for (t, z) in timbre.iter_mut().zip(zscore(&col)) {
            t[m] = z;
        }
    }
    // rhythm patterns relative to the song's average pattern
    for j in 0..N_RHYTHM {
        let mut m = 0.0;
        for r in rhythm.iter() {
            m += r[j];
        }
        m /= k.max(1) as f64;
        for r in rhythm.iter_mut() {
            r[j] -= m;
        }
    }
    for r in rhythm.iter_mut() {
        l2(r);
    }
    let ez = zscore(&energy);
    (0..k)
        .map(|i| {
            let mut v = [0.0f64; DIM];
            for j in 0..12 {
                v[j] = W_CHROMA * chroma[i][j];
            }
            let mut t = timbre[i];
            l2(&mut t);
            for j in 0..N_TIMBRE {
                v[12 + j] = W_TIMBRE * t[j];
            }
            for j in 0..N_RHYTHM {
                v[32 + j] = W_RHYTHM * rhythm[i][j];
            }
            v[40] = W_ENERGY * ez[i];
            v
        })
        .collect()
}
