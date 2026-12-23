//! Latency tap test (12 sec 5).

/// Click interval of the tap test: 100 BPM.
pub const CLICK_US: i64 = 600_000;
pub const CLICKS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapResult {
    /// The median offset in µs and how many taps it used.
    Offset { offset_us: i64, used: usize },
    /// Fewer than 8 taps remained: ask to try again.
    TryAgain { used: usize },
}

fn median(v: &mut [i64]) -> i64 {
    v.sort_unstable();
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        mpe_core::decimal::round_div64(v[n / 2 - 1] + v[n / 2], 2)
    }
}

/// Offset from tap times (µs, with offsets set to 0) against click times: discard the first 4
/// taps, then taps more than 150 ms from the median of the rest; the result is the median of
/// what remains, if at least 8 taps do.
pub fn tap_offset(taps_us: &[i64], clicks_us: &[i64]) -> TapResult {
    if clicks_us.is_empty() {
        return TapResult::TryAgain { used: 0 };
    }
    let offs: Vec<i64> = taps_us
        .iter()
        .skip(4)
        .map(|&t| {
            let i = clicks_us.partition_point(|&c| c <= t);
            let near = [i.checked_sub(1), Some(i).filter(|&i| i < clicks_us.len())]
                .into_iter()
                .flatten()
                .min_by_key(|&k| ((t - clicks_us[k]).abs(), k))
                .unwrap();
            t - clicks_us[near]
        })
        .collect();
    if offs.len() < 8 {
        return TapResult::TryAgain { used: offs.len() };
    }
    let m = median(&mut offs.clone());
    let mut kept: Vec<i64> = offs.into_iter().filter(|o| (o - m).abs() <= 150_000).collect();
    if kept.len() < 8 {
        return TapResult::TryAgain { used: kept.len() };
    }
    let used = kept.len();
    TapResult::Offset { offset_us: median(&mut kept), used }
}

/// The click times of the test starting at `t0_us`.
pub fn clicks(t0_us: i64) -> Vec<i64> {
    (0..CLICKS as i64).map(|i| t0_us + i * CLICK_US).collect()
}
