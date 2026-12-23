//! Alignment (spec 08): a monotone time map and a bar correspondence between two recordings,
//! either two encodes of one recording (`recording`, sec 3) or two performances of one song
//! (`version`, BAHA, sec 4).

pub mod recording;
pub mod version;

use mpe_core::{content_id, Diagnostics};
use serde_json::{json, Value};

pub use recording::{align_recording, refine_on_excerpt, ExcerptFit};
pub use version::{align_version, align_version_within, Side, MAX_ALIGN_CELLS};

pub const ALIGN_VERSION: &str = "mpe-align/1.0.0";

/// Beat-level ratio between B and A (sec 4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ratio {
    /// Same metrical level.
    One,
    /// B was tracked at twice A's rate: B's beats are taken every other beat.
    Half,
    /// B was tracked at half A's rate: B's bars are split in half.
    Double,
}

impl Ratio {
    pub fn name(self) -> &'static str {
        match self {
            Ratio::One => "1:1",
            Ratio::Half => "1:2",
            Ratio::Double => "2:1",
        }
    }
}

/// The result of an alignment; `to_artifact` writes `mpe.alignment/1`.
#[derive(Clone, Debug)]
pub struct Alignment {
    pub kind: &'static str,
    pub transposition: i32,
    pub ratio: Ratio,
    /// `(a_bar, b_bar)` in order; `-1` marks a gap.
    pub bar_pairs: Vec<(i64, i64)>,
    /// Anchors `(a_sample, b_sample)`, strictly increasing in both.
    pub time_map: Vec<(i64, i64)>,
    /// Permille.
    pub score: u16,
    pub coverage_a: u16,
    pub coverage_b: u16,
    /// A section label to the B label it maps to (sec 4.5), A labels in first-appearance order.
    pub label_map: Vec<(String, Option<String>)>,
}

impl Alignment {
    pub fn to_artifact(&self, a_beats_id: &str, b_beats_id: &str, diags: &Diagnostics) -> Value {
        let mut v = json!({
            "schema": "mpe.alignment/1",
            "version": ALIGN_VERSION,
            "kind": self.kind,
            "a_beats_id": a_beats_id,
            "b_beats_id": b_beats_id,
            "transposition_semitones": self.transposition,
            "beat_ratio": self.ratio.name(),
            "bar_pairs": self.bar_pairs.iter().map(|&(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "time_map": self.time_map.iter().map(|&(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "score": self.score,
            "coverage_a": self.coverage_a,
            "coverage_b": self.coverage_b,
            "diagnostics": serde_json::to_value(diags).unwrap_or(Value::Null),
        });
        if let Ok(id) = content_id(&v) {
            v["id"] = json!(id);
        }
        v
    }

    /// `map_A→B` (sec 5).
    pub fn a_to_b(&self, s: i64) -> Option<i64> {
        map(&self.time_map, s)
    }

    /// `map_B→A` (sec 5).
    pub fn b_to_a(&self, s: i64) -> Option<i64> {
        let inv: Vec<(i64, i64)> = self.time_map.iter().map(|&(a, b)| (b, a)).collect();
        map(&inv, s)
    }
}

/// Piecewise-linear integer map through anchors (sec 5): interpolation between neighbours,
/// extrapolation with the slope of the nearest 8 anchors. `None` without anchors.
pub fn map(anchors: &[(i64, i64)], s: i64) -> Option<i64> {
    let n = anchors.len();
    let lerp = |(a0, b0): (i64, i64), (a1, b1): (i64, i64), s: i64| {
        if a1 == a0 {
            b0
        } else {
            b0 + mpe_core::decimal::round_div((s - a0) as i128 * (b1 - b0) as i128, (a1 - a0) as i128) as i64
        }
    };
    match n {
        0 => None,
        1 => Some(anchors[0].1 + (s - anchors[0].0)),
        _ => {
            if s <= anchors[0].0 {
                Some(lerp(anchors[0], anchors[8.min(n - 1)], s))
            } else if s >= anchors[n - 1].0 {
                Some(lerp(anchors[n - 1 - 8.min(n - 1)], anchors[n - 1], s))
            } else {
                let k = anchors.partition_point(|x| x.0 <= s);
                Some(lerp(anchors[k - 1], anchors[k], s))
            }
        }
    }
}

/// Keeps anchors strictly increasing in both coordinates (the first of a conflict wins).
pub fn monotone(anchors: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(anchors.len());
    for p in anchors {
        if out.last().is_none_or(|l| p.0 > l.0 && p.1 > l.1) {
            out.push(p);
        }
    }
    out
}

fn permille(x: f64) -> u16 {
    mpe_core::dmath::round_half_even(x.clamp(0.0, 1.0) * 1000.0) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_interpolates_and_extrapolates() {
        let a: Vec<(i64, i64)> = (0..10).map(|k| (k * 1000, k * 2000 + 7)).collect();
        assert_eq!(map(&a, 1500), Some(3007));
        assert_eq!(map(&a, -1000), Some(-1993));
        assert_eq!(map(&a, 10_000), Some(20_007));
        assert_eq!(map(&[], 5), None);
    }

    #[test]
    fn monotone_drops_crossings() {
        assert_eq!(monotone(vec![(0, 0), (5, 3), (4, 9), (6, 3), (7, 8)]), vec![(0, 0), (5, 3), (7, 8)]);
    }
}
