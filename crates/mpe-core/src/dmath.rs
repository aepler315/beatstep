//! `dmath`: the only transcendental functions analysis code may call (spec 04 sec 2).
//!
//! Every function delegates to the pure-Rust `libm` crate at a pinned version, never to `std`'s
//! platform intrinsics, so results are identical on every target. No fused multiply-add anywhere.

pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}
pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}
pub fn exp(x: f64) -> f64 {
    libm::exp(x)
}
pub fn ln(x: f64) -> f64 {
    libm::log(x)
}
pub fn log10(x: f64) -> f64 {
    libm::log10(x)
}
pub fn pow(x: f64, y: f64) -> f64 {
    libm::pow(x, y)
}
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}
pub fn floor(x: f64) -> f64 {
    libm::floor(x)
}
pub fn sqrt(x: f64) -> f64 {
    libm::sqrt(x)
}

pub fn sinf(x: f32) -> f32 {
    libm::sinf(x)
}
pub fn cosf(x: f32) -> f32 {
    libm::cosf(x)
}
pub fn expf(x: f32) -> f32 {
    libm::expf(x)
}
pub fn lnf(x: f32) -> f32 {
    libm::logf(x)
}
pub fn log10f(x: f32) -> f32 {
    libm::log10f(x)
}
pub fn powf(x: f32, y: f32) -> f32 {
    libm::powf(x, y)
}
pub fn atan2f(y: f32, x: f32) -> f32 {
    libm::atan2f(y, x)
}
pub fn floorf(x: f32) -> f32 {
    libm::floorf(x)
}
pub fn log1pf(x: f32) -> f32 {
    libm::log1pf(x)
}
pub fn erff(x: f32) -> f32 {
    libm::erff(x)
}
pub fn sqrtf(x: f32) -> f32 {
    libm::sqrtf(x)
}

/// Round half to even (banker's rounding), f64.
pub fn round_half_even(x: f64) -> f64 {
    libm::rint(x)
}

/// Round half to even, f32.
pub fn round_half_evenf(x: f32) -> f32 {
    libm::rintf(x)
}

/// Fixed pairwise sum (spec 04 sec 2.2): left-to-right within blocks of 8, then a balanced binary tree over blocks.
pub fn pairwise_sum(xs: &[f32]) -> f32 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut blocks: Vec<f32> = xs
        .chunks(8)
        .map(|c| {
            let mut s = 0.0f32;
            for &v in c {
                s += v;
            }
            s
        })
        .collect();
    while blocks.len() > 1 {
        let mut next = Vec::with_capacity(blocks.len().div_ceil(2));
        for pair in blocks.chunks(2) {
            next.push(if pair.len() == 2 { pair[0] + pair[1] } else { pair[0] });
        }
        blocks = next;
    }
    blocks[0]
}

/// Left-to-right sum.
pub fn seq_sum(xs: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for &v in xs {
        s += v;
    }
    s
}

/// `e^x` for every element, in place: an inlined `f32` kernel (range reduction by `ln 2` in
/// two parts, a degree-6 polynomial, scaling by building the exponent bits) written with plain
/// multiplies, adds and integer bit operations, so it gives the same bits on every target and
/// vectorizes. Inputs are clamped to `[-87, 88]` first, so very negative inputs give about
/// `1.6e-38` rather than 0. Relative error below 2·10⁻⁷. For bulk use in neural inference
/// (softmax); everything else uses `expf`.
pub fn exp_slice_f32(xs: &mut [f32]) {
    const LOG2E: f32 = core::f32::consts::LOG2_E;
    const LN2_HI: f32 = 0.693_145_75;
    const LN2_LO: f32 = 1.428_606_8e-6;
    const SHIFT: f32 = 12_582_912.0; // 1.5·2^23: adding it rounds to an integer
    for x in xs.iter_mut() {
        let c = x.clamp(-87.0, 88.0);
        let t = c * LOG2E + SHIFT;
        let ni = (t.to_bits() as i32).wrapping_sub(0x4B40_0000);
        let n = t - SHIFT;
        let r = (c - n * LN2_HI) - n * LN2_LO;
        let p = 1.0
            + r * (1.0
                + r * (0.5 + r * (0.166_666_67 + r * (0.041_666_668 + r * (0.008_333_334 + r * 0.001_388_889)))));
        *x = p * f32::from_bits(((ni + 127) as u32) << 23);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounding_is_half_even() {
        assert_eq!(round_half_even(0.5), 0.0);
        assert_eq!(round_half_even(1.5), 2.0);
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(-0.5), -0.0);
        assert_eq!(round_half_evenf(3.5), 4.0);
    }
    #[test]
    fn pairwise_tree_shape() {
        let v: Vec<f32> = (1..=20).map(|x| x as f32).collect();
        assert_eq!(pairwise_sum(&v), 210.0);
        assert_eq!(pairwise_sum(&[]), 0.0);
    }

    #[test]
    fn exp_slice_matches_expf() {
        let mut xs: Vec<f32> = (0..20_000).map(|i| -100.0 + i as f32 * 0.0095).collect();
        let want: Vec<f32> = xs.iter().map(|&x| super::expf(x.clamp(-87.0, 88.0))).collect();
        super::exp_slice_f32(&mut xs);
        for (g, w) in xs.iter().zip(&want) {
            assert!(((g - w) / w).abs() < 4e-7, "{g} vs {w}");
        }
    }
}
