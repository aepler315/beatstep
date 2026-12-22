//! In-repo scalar radix-2 FFT (04 sec 2.1). Twiddles come from `dmath` in f64, rounded to f32.
//! Real input uses the half-length packing trick with a fixed post-processing order.

use mpe_core::dmath;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C32 {
    pub re: f32,
    pub im: f32,
}

/// Complex FFT plan for a power-of-two size.
pub struct Fft {
    n: usize,
    /// `w[k] = exp(-2πi k / n)`, k < n/2.
    tw: Vec<C32>,
    rev: Vec<u32>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n >= 2, "FFT size must be a power of two");
        let mut tw = Vec::with_capacity(n / 2);
        for k in 0..n / 2 {
            let a = -2.0 * core::f64::consts::PI * k as f64 / n as f64;
            tw.push(C32 { re: dmath::cos(a) as f32, im: dmath::sin(a) as f32 });
        }
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
        Fft { n, tw, rev }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// In-place forward transform (decimation in time, iterative).
    pub fn forward(&self, x: &mut [C32]) {
        let n = self.n;
        assert_eq!(x.len(), n);
        for i in 0..n {
            let j = self.rev[i] as usize;
            if j > i {
                x.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            let mut start = 0;
            while start < n {
                for k in 0..half {
                    let w = self.tw[k * step];
                    let a = x[start + k];
                    let b = x[start + k + half];
                    let t = C32 { re: b.re * w.re - b.im * w.im, im: b.re * w.im + b.im * w.re };
                    x[start + k] = C32 { re: a.re + t.re, im: a.im + t.im };
                    x[start + k + half] = C32 { re: a.re - t.re, im: a.im - t.im };
                }
                start += len;
            }
            len *= 2;
        }
    }
}

/// Real FFT of size `n` via a complex FFT of size `n/2`.
pub struct RealFft {
    n: usize,
    half: Fft,
    /// `exp(-2πi k / n)` for k <= n/2.
    tw: Vec<C32>,
    buf: Vec<C32>,
}

impl RealFft {
    pub fn new(n: usize) -> RealFft {
        assert!(n.is_power_of_two() && n >= 4);
        let tw = (0..=n / 2)
            .map(|k| {
                let a = -2.0 * core::f64::consts::PI * k as f64 / n as f64;
                C32 { re: dmath::cos(a) as f32, im: dmath::sin(a) as f32 }
            })
            .collect();
        RealFft { n, half: Fft::new(n / 2), tw, buf: vec![C32::default(); n / 2] }
    }

    /// Spectrum bins `0..=n/2` of real input `x` (length n) into `out`.
    pub fn forward(&mut self, x: &[f32], out: &mut [C32]) {
        let n = self.n;
        let h = n / 2;
        assert_eq!(x.len(), n);
        assert_eq!(out.len(), h + 1);
        for k in 0..h {
            self.buf[k] = C32 { re: x[2 * k], im: x[2 * k + 1] };
        }
        self.half.forward(&mut self.buf);
        let z = &self.buf;
        // X[k] = E[k] + W^k O[k], E = (Z[k] + conj Z[h-k]) / 2, O = (Z[k] - conj Z[h-k]) / (2i)
        for k in 0..=h {
            let zk = z[k % h];
            let zc = z[(h - k) % h];
            let zc = C32 { re: zc.re, im: -zc.im };
            let e = C32 { re: 0.5 * (zk.re + zc.re), im: 0.5 * (zk.im + zc.im) };
            let d = C32 { re: zk.re - zc.re, im: zk.im - zc.im };
            // d / (2i) = (d.im / 2, -d.re / 2)
            let o = C32 { re: 0.5 * d.im, im: -0.5 * d.re };
            let w = self.tw[k];
            let wo = C32 { re: w.re * o.re - w.im * o.im, im: w.re * o.im + w.im * o.re };
            out[k] = C32 { re: e.re + wo.re, im: e.im + wo.im };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(x: &[f32]) -> Vec<(f64, f64)> {
        let n = x.len();
        (0..=n / 2)
            .map(|k| {
                let mut re = 0.0;
                let mut im = 0.0;
                for (i, &v) in x.iter().enumerate() {
                    let a = -2.0 * std::f64::consts::PI * (k * i) as f64 / n as f64;
                    re += v as f64 * mpe_core::dmath::cos(a);
                    im += v as f64 * mpe_core::dmath::sin(a);
                }
                (re, im)
            })
            .collect()
    }

    #[test]
    fn real_fft_matches_naive() {
        let mut r = mpe_core::Pcg32::new(3, 4);
        for &n in &[16usize, 256, 2048] {
            let x: Vec<f32> = (0..n).map(|_| r.below(2001) as f32 / 1000.0 - 1.0).collect();
            let mut f = RealFft::new(n);
            let mut out = vec![C32::default(); n / 2 + 1];
            f.forward(&x, &mut out);
            let want = naive(&x);
            for (k, (a, b)) in out.iter().zip(&want).enumerate() {
                let (dr, di) = (a.re as f64 - b.0, a.im as f64 - b.1);
                let err = mpe_core::dmath::sqrt(dr * dr + di * di);
                assert!(err < 1e-3 * mpe_core::dmath::sqrt(n as f64), "n={n} k={k} err={err}");
            }
        }
    }
}
