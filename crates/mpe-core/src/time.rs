//! Normative integer time conversions (spec 03 sec 1). Floor division throughout, computed in i128.

use crate::{round_div, SR, TICK_HZ};

fn floor_div(n: i128, d: i128) -> i64 {
    n.div_euclid(d) as i64
}

/// Nearest physics tick for an analysis sample index (half rounds up).
pub fn sample_to_tick(s: i64) -> i64 {
    let (s, sr, t) = (s as i128, SR as i128, TICK_HZ as i128);
    floor_div(2 * s * t + sr, 2 * sr)
}

/// Nearest sample for a tick (half rounds up).
pub fn tick_to_sample(tick: i64) -> i64 {
    let (k, sr, t) = (tick as i128, SR as i128, TICK_HZ as i128);
    floor_div(2 * k * sr + t, 2 * t)
}

/// Nearest microsecond for a sample (half rounds up).
pub fn sample_to_us(s: i64) -> i64 {
    let (s, sr) = (s as i128, SR as i128);
    floor_div(2 * s * 1_000_000 + sr, 2 * sr)
}

/// Nearest sample for a microsecond value (half rounds up). Inverse helper for the runtime.
pub fn us_to_sample(us: i64) -> i64 {
    let (u, sr) = (us as i128, SR as i128);
    floor_div(2 * u * sr + 1_000_000, 2_000_000)
}

/// Tempo in milli-BPM for a beat period in samples: `round_div(60_000 · SR, period)`.
pub fn bpm_milli(period_samples: i64) -> i64 {
    assert!(period_samples > 0);
    round_div(60_000 * SR as i128, period_samples as i128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn det03_vectors() {
        for (s, t) in [
            (0, 0),
            (45, 0),
            (46, 1),
            (91, 1),
            (92, 1),
            (22050, 240),
            (1102500, 12000),
        ] {
            assert_eq!(sample_to_tick(s), t, "sample {s}");
        }
        assert_eq!(bpm_milli(11025), 120_000);
        assert_eq!(tick_to_sample(240), 22050);
        assert_eq!(sample_to_us(22050), 1_000_000);
    }
}
