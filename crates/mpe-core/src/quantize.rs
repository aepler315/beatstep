//! Float → integer quantization at module boundaries (spec 04 sec 2.4).
//!
//! NaN never reaches an artifact: it maps to 0 and pushes an `error` diag `CORE_NAN_QUANTIZED`
//! (DET-06). Spec 04 sec 1 also asks for a debug-build panic, which contradicts DET-06
//! ("no panic"); this crate follows DET-06 in every build so tests and release behave the same.

use crate::diag::{Diag, Diagnostics};
use crate::dmath::{round_half_even, round_half_evenf};
use crate::HOP;

pub const NAN_CODE: &str = "CORE_NAN_QUANTIZED";

fn nan_hit(diags: &mut Diagnostics, what: &str) {
    diags.push(Diag::error(
        NAN_CODE,
        format!("NaN reached quantization in {what}; mapped to 0"),
    ));
}

pub fn quantize_permille(x: f32, lo: f32, hi: f32, diags: &mut Diagnostics) -> u16 {
    quantize_scaled(x, lo, hi, 1000.0, diags, "quantize_permille") as u16
}

pub fn quantize_q16(x: f32, lo: f32, hi: f32, diags: &mut Diagnostics) -> u16 {
    quantize_scaled(x, lo, hi, 65535.0, diags, "quantize_q16") as u16
}

fn quantize_scaled(
    x: f32,
    lo: f32,
    hi: f32,
    scale: f32,
    diags: &mut Diagnostics,
    what: &str,
) -> u32 {
    let v = (x - lo) / (hi - lo) * scale;
    if v.is_nan() {
        nan_hit(diags, what);
        return 0;
    }
    let r = round_half_evenf(v);
    if r <= 0.0 {
        0
    } else if r >= scale {
        scale as u32
    } else {
        r as u32
    }
}

/// `frame·HOP + round_half_even(offset·HOP) + HOP_CENTER` with `HOP_CENTER = HOP/2`.
pub fn time_to_sample(frame: i64, offset: f32, diags: &mut Diagnostics) -> i64 {
    let o = offset as f64 * HOP as f64;
    if o.is_nan() {
        nan_hit(diags, "time_to_sample");
        return frame * HOP + HOP / 2;
    }
    frame * HOP + round_half_even(o) as i64 + HOP / 2
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clamps_and_rounds() {
        let mut d = vec![];
        assert_eq!(quantize_permille(0.5, 0.0, 1.0, &mut d), 500);
        assert_eq!(quantize_permille(2.0, 0.0, 1.0, &mut d), 1000);
        assert_eq!(quantize_permille(-1.0, 0.0, 1.0, &mut d), 0);
        assert_eq!(quantize_q16(1.0, 0.0, 1.0, &mut d), 65535);
        assert!(d.is_empty());
    }
    #[test]
    fn det06_nan_diag_no_panic() {
        let mut d = vec![];
        assert_eq!(quantize_permille(f32::NAN, 0.0, 1.0, &mut d), 0);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].code, NAN_CODE);
        assert_eq!(d[0].level, crate::Level3::Error);
    }
}
