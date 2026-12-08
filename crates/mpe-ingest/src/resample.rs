//! Rational polyphase resampler to 22 050 Hz (spec 05 sec 2.3).
//!
//! The kernel is computed in f64 with `dmath` and rounded to f32. Output sums run in f32
//! with the input index ascending. Input beyond the ends is zero.

use mpe_core::dmath;
use mpe_core::SR;

/// Zero crossings on each side of the kernel. [design]
pub const ZERO_CROSSINGS: u64 = 16;
/// Kaiser beta. [design]
pub const BETA: f64 = 8.6;
/// Cutoff as a share of the lower Nyquist. [design]
pub const CUTOFF: f64 = 0.92;

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// `(L, M)` with `L/M = 22050/fs` in lowest terms.
pub fn ratio(fs: u32) -> (u64, u64) {
    let g = gcd(SR as u64, fs as u64);
    (SR as u64 / g, fs as u64 / g)
}

/// `I0(z) = Σ_{m=0}^{30} ((z/2)^m / m!)²` with a fixed 31 terms.
pub fn bessel_i0(z: f64) -> f64 {
    let half = z / 2.0;
    let mut t = 1.0f64;
    let mut sum = 1.0f64;
    for m in 1..=30u32 {
        t = t * half / (m as f64);
        sum += t * t;
    }
    sum
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let px = core::f64::consts::PI * x;
        dmath::sin(px) / px
    }
}

/// Kernel `h[k]` for `k = -K..=K`, stored at index `k + K`.
pub fn kernel(l: u64, m: u64) -> Vec<f32> {
    let mx = l.max(m);
    let fc = CUTOFF * 0.5 / mx as f64;
    let kk = ZERO_CROSSINGS * mx;
    let i0b = bessel_i0(BETA);
    let mut h = Vec::with_capacity((2 * kk + 1) as usize);
    for idx in 0..=(2 * kk) {
        let k = idx as i64 - kk as i64;
        let x = k as f64 / kk as f64;
        let w = bessel_i0(BETA * dmath::sqrt(1.0 - x * x)) / i0b;
        let v = 2.0 * fc * sinc(2.0 * fc * k as f64) * w * l as f64;
        h.push(v as f32);
    }
    h
}

/// Output length `ceil(n · L / M)`.
pub fn out_len(n: usize, l: u64, m: u64) -> usize {
    let num = n as u128 * l as u128;
    num.div_ceil(m as u128) as usize
}

/// Resample mono `x` from `fs` to 22 050 Hz.
pub fn resample(x: &[f32], fs: u32) -> Vec<f32> {
    if fs == SR as u32 {
        return x.to_vec();
    }
    let (l, m) = ratio(fs);
    let h = kernel(l, m);
    let kk = (ZERO_CROSSINGS * l.max(m)) as i128;
    let n_out = out_len(x.len(), l, m);
    let n_in = x.len() as i128;
    let (li, mi) = (l as i128, m as i128);
    let mut y = Vec::with_capacity(n_out);
    for j in 0..n_out as i128 {
        let c = j * mi;
        // i with |c - i·L| <= K  =>  (c-K)/L <= i <= (c+K)/L
        let lo = (c - kk).div_euclid(li) + if (c - kk).rem_euclid(li) == 0 { 0 } else { 1 };
        let hi = (c + kk).div_euclid(li);
        let lo = lo.max(0);
        let hi = hi.min(n_in - 1);
        let mut acc = 0.0f32;
        let mut i = lo;
        while i <= hi {
            let k = c - i * li;
            acc += x[i as usize] * h[(k + kk) as usize];
            i += 1;
        }
        y.push(acc);
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratios() {
        assert_eq!(ratio(44100), (1, 2));
        assert_eq!(ratio(48000), (147, 320));
        assert_eq!(ratio(32000), (441, 640));
        assert_eq!(ratio(96000), (147, 640));
    }

    #[test]
    fn identity_and_length() {
        let x: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        assert_eq!(resample(&x, 22050), x);
        assert_eq!(resample(&x, 44100).len(), 500);
        assert_eq!(resample(&x[..999], 44100).len(), 500);
        assert_eq!(resample(&x, 48000).len(), out_len(1000, 147, 320));
    }
}
