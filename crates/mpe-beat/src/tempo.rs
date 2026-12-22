//! Tempo (05 sec 5): windowed autocorrelation, log-Gaussian prior, octave handling and a
//! local period per window.

use mpe_core::dmath;

pub const WIN: usize = 689; // 8 s of frames
pub const WIN_HOP: usize = 172; // 2 s of frames
pub const TAU_MIN: usize = 21;
pub const TAU_MAX: usize = 129;
pub const TAU0: f64 = 43.07;
pub const SIGMA: f64 = 0.9;
/// Local period search range: |log2(τ/P)| ≤ 0.3.
pub const LOCAL_RANGE: f64 = 0.5;

pub fn prior(tau: f64) -> f64 {
    let z = dmath::ln(tau / TAU0) / core::f64::consts::LN_2 / SIGMA;
    dmath::exp(-0.5 * z * z)
}

/// Window start frames. A song shorter than one window gets one window over all of it. When
/// the hop leaves frames after the last window, one more window ends on the last frame.
/// [`analyze_windows`] decides whether that one is used (SPEC-NOTES 24j).
pub fn windows(nf: usize) -> Vec<(usize, usize)> {
    if nf <= WIN {
        return vec![(0, nf)];
    }
    let mut v = Vec::new();
    let mut s = 0;
    while s + WIN <= nf {
        v.push((s, s + WIN));
        s += WIN_HOP;
    }
    if v.last().is_some_and(|&(_, e)| e < nf) {
        v.push((nf - WIN, nf));
    }
    v
}

/// `A_w(τ)` for τ in 0..=2·TAU_MAX: `Σ O(n)O(n+τ) / Σ O(n)²` with both n and n+τ in the
/// window; `None` for a window without energy.
pub fn acf(o: &[f32], (s, e): (usize, usize)) -> Option<Vec<f32>> {
    let mut den = 0.0f32;
    for &v in &o[s..e] {
        den += v * v;
    }
    if den <= 0.0 {
        return None;
    }
    let mut a = vec![0.0f32; 2 * TAU_MAX + 1];
    for (tau, slot) in a.iter_mut().enumerate() {
        let mut num = 0.0f32;
        let mut n = s;
        while n + tau < e {
            num += o[n] * o[n + tau];
            n += 1;
        }
        *slot = num / den;
    }
    Some(a)
}

/// Windows and their autocorrelations. The window ending on the last frame overlaps the one
/// before it, so averaging it in would count the end of the song twice and pull the global tempo
/// toward it. It is kept only when no regular window has energy (SPEC-NOTES 24j).
#[allow(clippy::type_complexity)]
fn analyze_windows(o: &[f32]) -> (Vec<(usize, usize)>, Vec<Option<Vec<f32>>>) {
    let mut wins = windows(o.len());
    let regular = wins.iter().take_while(|&&(s, _)| s % WIN_HOP == 0).count();
    let mut acfs: Vec<Option<Vec<f32>>> = wins[..regular].iter().map(|&w| acf(o, w)).collect();
    if acfs.iter().any(Option::is_some) {
        wins.truncate(regular);
    } else {
        acfs.extend(wins[regular..].iter().map(|&w| acf(o, w)));
    }
    (wins, acfs)
}

pub struct Tempo {
    /// Global period in frames (refined).
    pub period: f64,
    /// `(period frames, weight permille)`, best first.
    pub candidates: Vec<(f64, u16)>,
    pub ambiguity: u16,
    /// Local period per frame.
    pub local: Vec<f64>,
    /// Whether any window had onset energy.
    pub has_energy: bool,
}

fn refine(s: &[f64], t: usize, lo: usize, hi: usize) -> f64 {
    if t <= lo || t >= hi {
        return t as f64;
    }
    let (a, b, c) = (s[t - 1], s[t], s[t + 1]);
    let den = a - 2.0 * b + c;
    if den == 0.0 {
        t as f64
    } else {
        t as f64 + (0.5 * (a - c) / den).clamp(-0.5, 0.5)
    }
}

pub fn estimate(o: &[f32]) -> Tempo {
    let nf = o.len();
    let (wins, acfs) = analyze_windows(o);
    let live: Vec<&Vec<f32>> = acfs.iter().flatten().collect();
    let has_energy = !live.is_empty();
    // A(τ) = mean over windows with energy, summed in window order.
    let mut a = vec![0.0f64; 2 * TAU_MAX + 1];
    if has_energy {
        for (tau, slot) in a.iter_mut().enumerate() {
            let mut s = 0.0f64;
            for w in &live {
                s += w[tau] as f64;
            }
            *slot = s / live.len() as f64;
        }
    }
    let mut s = vec![0.0f64; TAU_MAX + 2];
    for (t, slot) in s.iter_mut().enumerate().take(TAU_MAX + 1).skip(TAU_MIN) {
        // The spec's +½A(τ/2) term is dropped (docs/SPEC-NOTES.md): on a plain pulse it
        // equals A(τ) at the doubled period and so pushes every tempo toward the slower octave.
        *slot = prior(t as f64) * (a[t] + 0.5 * a[2 * t]);
    }
    let mut best = TAU_MIN;
    for t in TAU_MIN..=TAU_MAX {
        if s[t] > s[best] {
            best = t;
        }
    }
    let period = if has_energy { refine(&s, best, TAU_MIN, TAU_MAX) } else { 43.0 };

    // Up to three interior local maxima of S, best first (ties: shorter period first).
    let mut peaks: Vec<usize> =
        (TAU_MIN + 1..TAU_MAX).filter(|&t| s[t] > s[t - 1] && s[t] >= s[t + 1] && s[t] > 0.0).collect();
    peaks.sort_by(|&x, &y| s[y].total_cmp(&s[x]).then(x.cmp(&y)));
    peaks.truncate(3);
    let total: f64 = peaks.iter().map(|&t| s[t]).fold(0.0, |acc, v| acc + v);
    let candidates = peaks
        .iter()
        .map(|&t| {
            let w = if total > 0.0 { dmath::round_half_even(1000.0 * s[t] / total) as u16 } else { 0 };
            (refine(&s, t, TAU_MIN, TAU_MAX), w)
        })
        .collect();

    let s_at = |p: f64| {
        let t = dmath::round_half_even(p) as i64;
        if t >= TAU_MIN as i64 && t <= TAU_MAX as i64 {
            s[t as usize]
        } else {
            0.0
        }
    };
    let sp = s_at(period);
    let ambiguity = if sp > 0.0 {
        let r = 1000.0 * s_at(period / 2.0).max(s_at(period * 2.0)) / sp;
        dmath::round_half_even(r.min(1000.0)) as u16
    } else {
        0
    };

    let local = local_period(&wins, &acfs, period, nf);
    Tempo { period, candidates, ambiguity, local, has_energy }
}

/// Local periods around a new global period `p` (used after the octave check in lib.rs).
pub fn local_for(o: &[f32], p: f64) -> Vec<f64> {
    let nf = o.len();
    let (wins, acfs) = analyze_windows(o);
    local_period(&wins, &acfs, p, nf)
}

/// 05 sec 5.3. Window periods are refined parabolically (our choice: integer lags alone would
/// quantize the local period to about 2 %), median-filtered over 5 windows (lower middle for
/// even counts at the ends), and interpolated linearly between window centers.
fn local_period(wins: &[(usize, usize)], acfs: &[Option<Vec<f32>>], p: f64, nf: usize) -> Vec<f64> {
    let lo = (p * dmath::pow(2.0, -LOCAL_RANGE)).ceil().max(1.0) as usize;
    let hi = ((p * dmath::pow(2.0, LOCAL_RANGE)).floor() as usize).min(2 * TAU_MAX - 1);
    let raw: Vec<f64> = acfs
        .iter()
        .map(|a| match a {
            None => p,
            Some(a) => {
                let sc: Vec<f64> = (0..=hi + 1).map(|t| prior(t.max(1) as f64) * a[t] as f64).collect();
                let mut best = lo;
                for t in lo..=hi {
                    if sc[t] > sc[best] {
                        best = t;
                    }
                }
                if sc[best] <= 0.0 {
                    p
                } else {
                    refine(&sc, best, lo, hi)
                }
            }
        })
        .collect();
    let med: Vec<f64> = (0..raw.len())
        .map(|i| {
            let a = i.saturating_sub(2);
            let b = (i + 2).min(raw.len() - 1);
            let mut v = raw[a..=b].to_vec();
            v.sort_by(|x, y| x.total_cmp(y));
            v[(v.len() - 1) / 2]
        })
        .collect();
    let centers: Vec<f64> = wins.iter().map(|&(s, e)| (s + e) as f64 / 2.0).collect();
    (0..nf)
        .map(|n| {
            let x = n as f64;
            if x <= centers[0] {
                return med[0];
            }
            let last = centers.len() - 1;
            if x >= centers[last] {
                return med[last];
            }
            let mut j = 0;
            while centers[j + 1] < x {
                j += 1;
            }
            let t = (x - centers[j]) / (centers[j + 1] - centers[j]);
            med[j] + (med[j + 1] - med[j]) * t
        })
        .collect()
}

#[cfg(test)]
mod tail_tests {
    use super::*;

    #[test]
    fn the_last_window_ends_on_the_last_frame() {
        for nf in [WIN, WIN + 1, 850, WIN + WIN_HOP, WIN + WIN_HOP + 1, 5000] {
            let w = windows(nf);
            assert_eq!(w.last().unwrap().1, nf, "{nf}");
            assert!(w.iter().all(|&(s, e)| e - s == WIN.min(nf)), "{nf}");
        }
    }

    #[test]
    fn onsets_only_in_the_tail_still_count() {
        // 850 frames with clicks at 710, 750, 790 and 830: the hop's only window is [0, 689).
        let mut o = vec![0.0f32; 850];
        for f in [710, 750, 790, 830] {
            o[f] = 1.0;
        }
        let t = estimate(&o);
        assert!(t.has_energy);
        assert!((t.period - 40.0).abs() < 1.0, "{}", t.period);
    }

    #[test]
    fn the_tail_is_not_counted_twice() {
        // Clicks every 43 frames, then every 30 in the last stretch: with energy in the regular
        // windows, only those are analyzed.
        let mut o = vec![0.0f32; WIN + WIN_HOP + 100];
        let mut f = 0;
        while f < o.len() {
            o[f] = 1.0;
            f += if f < WIN { 43 } else { 30 };
        }
        let (wins, acfs) = analyze_windows(&o);
        assert_eq!(wins, [(0, WIN), (WIN_HOP, WIN_HOP + WIN)]);
        assert_eq!(acfs.len(), 2);
    }
}
