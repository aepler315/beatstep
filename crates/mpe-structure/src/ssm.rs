//! Self-similarity, repetition stripes and boundary evidence (06 sec 3).

use crate::features::{CHROMA, DIM};
use mpe_core::dmath;

/// Square matrix, row-major.
#[derive(Debug, Clone)]
pub struct Mat {
    pub n: usize,
    pub v: Vec<f64>,
}

impl Mat {
    pub fn at(&self, i: usize, j: usize) -> f64 {
        self.v[i * self.n + j]
    }
}

pub fn norm(v: &[f64; DIM]) -> f64 {
    let mut s = 0.0;
    for x in v {
        s += x * x;
    }
    dmath::sqrt(s)
}

/// `cos(v_i, v_j)` with `v_j`'s chroma rotated by `r` semitones; 0 if either vector is zero.
pub fn cos_shift(a: &[f64; DIM], na: f64, b: &[f64; DIM], nb: f64, r: usize) -> f64 {
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    let mut s = 0.0;
    for c in CHROMA {
        s += a[c] * b[(c + r) % 12];
    }
    for j in 12..DIM {
        s += a[j] * b[j];
    }
    s / (na * nb)
}

/// `S(i, j) = (cos(v_i, v_j) + 1) / 2`.
pub fn ssm(v: &[[f64; DIM]]) -> Mat {
    let n = v.len();
    let norms: Vec<f64> = v.iter().map(norm).collect();
    let mut out = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            out[i * n + j] = (cos_shift(&v[i], norms[i], &v[j], norms[j], 0) + 1.0) / 2.0;
        }
    }
    Mat { n, v: out }
}

/// Foote novelty at one scale (Gaussian-tapered checkerboard, half-size `h`). Offsets run over
/// `[−h, h)` with bar `k` itself on the future side, and cells outside the matrix count 0.
pub fn novelty(s: &Mat, h: usize) -> Vec<f64> {
    let n = s.n as i64;
    // centred on the matrix mean, so the zero padding outside the matrix reads as "average"
    // rather than "dissimilar" and the first and last bars get no edge spike
    let mut mean = 0.0;
    for x in &s.v {
        mean += x;
    }
    mean /= s.v.len().max(1) as f64;
    let hi = h as i64;
    let sig2 = 2.0 * (h as f64 / 2.0) * (h as f64 / 2.0);
    let mut g = Vec::with_capacity((2 * h) * (2 * h));
    for a in -hi..hi {
        for b in -hi..hi {
            let sa = if a >= 0 { 1.0 } else { -1.0 };
            let sb = if b >= 0 { 1.0 } else { -1.0 };
            g.push(sa * sb * dmath::exp(-((a * a + b * b) as f64) / sig2));
        }
    }
    (0..n)
        .map(|k| {
            let mut t = 0.0;
            let mut gi = 0;
            for a in -hi..hi {
                for b in -hi..hi {
                    let (i, j) = (k + a, k + b);
                    if i >= 0 && j >= 0 && i < n && j < n {
                        t += g[gi] * (s.at(i as usize, j as usize) - mean);
                    }
                    gi += 1;
                }
            }
            t
        })
        .collect()
}

/// `N(k) = ½·N_4/max N_4 + ½·N_8/max N_8` (a scale whose maximum is not positive adds 0).
pub fn multiscale_novelty(s: &Mat) -> Vec<f64> {
    let mut out = vec![0.0; s.n];
    for h in [4usize, 8] {
        let nh = novelty(s, h);
        let m = nh.iter().fold(f64::NEG_INFINITY, |m, &x| m.max(x));
        if m > 0.0 {
            for (o, x) in out.iter_mut().zip(&nh) {
                *o += 0.5 * x / m;
            }
        }
    }
    out
}

pub const STRIPE_MIN: usize = 4;
pub const STRIPE_THRESHOLD: f64 = 0.8;

/// Repetition stripes: for each lag `ℓ ≥ 1`, `R(i, ℓ) = S(i, i+ℓ)` smoothed with a 4-bar box
/// over `i − 1 ..= i + 2` (clipped); a stripe is a run of at least 4 bars with smoothed
/// `R > 0.8`. Returns `(first bar, bars, lag)` per stripe.
pub fn stripes(s: &Mat) -> Vec<(usize, usize, usize)> {
    let n = s.n;
    let mut out = Vec::new();
    for lag in 1..n {
        let m = n - lag;
        let raw: Vec<f64> = (0..m).map(|i| s.at(i, i + lag)).collect();
        let mut run_start: Option<usize> = None;
        for i in 0..=m {
            let high = i < m && {
                let lo = i.saturating_sub(1);
                let hi = (i + 2).min(m - 1);
                let mut t = 0.0;
                for x in &raw[lo..=hi] {
                    t += x;
                }
                t / (hi - lo + 1) as f64 > STRIPE_THRESHOLD
            };
            match (high, run_start) {
                (true, None) => run_start = Some(i),
                (false, Some(a)) => {
                    if i - a >= STRIPE_MIN {
                        out.push((a, i - a, lag));
                    }
                    run_start = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// `Q(k)`: stripe ends (both copies, start and one past the end) landing on bar `k`,
/// normalized by the maximum.
pub fn stripe_cue(n: usize, st: &[(usize, usize, usize)]) -> Vec<f64> {
    let mut q = vec![0.0f64; n];
    for &(a, len, lag) in st {
        for k in [a, a + len, a + lag, a + lag + len] {
            if k < n {
                q[k] += 1.0;
            }
        }
    }
    let m = q.iter().fold(0.0f64, |m, &x| m.max(x));
    if m > 0.0 {
        for x in q.iter_mut() {
            *x /= m;
        }
    }
    q
}

/// Boundary evidence `E(k) = 0.7·N(k) + 0.3·Q(k)`.
pub fn evidence(s: &Mat) -> Vec<f64> {
    let nv = multiscale_novelty(s);
    let q = stripe_cue(s.n, &stripes(s));
    nv.iter().zip(&q).map(|(a, b)| 0.7 * a + 0.3 * b).collect()
}
