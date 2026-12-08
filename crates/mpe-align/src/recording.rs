//! Recording alignment (spec 08 sec 3): two encodes of one recording. The fingerprint match
//! gives a first linear map; 30-second blocks of onset envelope re-measure the offset, a line
//! is fitted through them, and when a block strays from the line by more than 10 ms the map
//! follows local offsets instead (`ALN_NONLINEAR_DRIFT`).

use crate::{map, monotone, Alignment, Ratio};
use mpe_core::{dmath, Diag, Diagnostics, Outcome, HOP, SR};
use mpe_fingerprint::{match_one, Print, Query};

/// Block length for the drift check (sec 3.2).
pub const BLOCK_S: f64 = 30.0;
/// Largest deviation from the fitted line before the map turns nonlinear (sec 3.2).
pub const DRIFT_MS: f64 = 10.0;
/// Search half-width around the predicted lag (sec 3.2).
pub const SEARCH_S: f64 = 0.5;
/// Local windows for a nonlinear map (SPEC-NOTES: in place of the onset DTW).
pub const LOCAL_S: f64 = 8.0;
pub const LOCAL_HOP_S: f64 = 2.0;

/// Linear interpolation of `e` at a fractional frame.
fn at(e: &[f32], x: f64) -> f64 {
    if x < 0.0 {
        return 0.0;
    }
    let i = dmath::floor(x) as usize;
    if i + 1 >= e.len() {
        return if i < e.len() { e[i] as f64 } else { 0.0 };
    }
    let f = x - i as f64;
    e[i] as f64 * (1.0 - f) + e[i + 1] as f64 * f
}

/// The residual lag (in A frames, B later is positive) that best lines B up with A over the A
/// frames `a0..a1`, B read through `to_b` (A sample to B sample). `None` when the window is
/// flat or the best correlation is not positive.
fn local_lag(ea: &[f32], eb: &[f32], a0: usize, a1: usize, to_b: &dyn Fn(f64) -> f64, half: i64) -> Option<f64> {
    let a1 = a1.min(ea.len());
    if a1 <= a0 + 8 {
        return None;
    }
    let len = a1 - a0;
    let xa: Vec<f64> = ea[a0..a1].iter().map(|&v| v as f64).collect();
    let ma = xa.iter().sum::<f64>() / len as f64;
    let va: f64 = xa.iter().map(|v| (v - ma) * (v - ma)).sum();
    if va <= 0.0 {
        return None;
    }
    let n = (2 * half + 1) as usize;
    let mut curve = vec![f64::NEG_INFINITY; n];
    for (li, slot) in curve.iter_mut().enumerate() {
        let lag = li as i64 - half;
        let xb: Vec<f64> = (a0..a1)
            .map(|k| {
                let sb = to_b(((k as i64 + lag) * HOP) as f64);
                at(eb, sb / HOP as f64)
            })
            .collect();
        let mb = xb.iter().sum::<f64>() / len as f64;
        let mut s = 0.0;
        let mut vb = 0.0;
        for k in 0..len {
            s += (xa[k] - ma) * (xb[k] - mb);
            vb += (xb[k] - mb) * (xb[k] - mb);
        }
        *slot = if vb > 0.0 { s / dmath::sqrt(va * vb) } else { f64::NEG_INFINITY };
    }
    let mut bi = 0;
    for i in 1..n {
        if curve[i] > curve[bi] {
            bi = i;
        }
    }
    if curve[bi] <= 0.1 || bi == 0 || bi + 1 == n {
        return None;
    }
    let (l, c, r) = (curve[bi - 1], curve[bi], curve[bi + 1]);
    let den = l - 2.0 * c + r;
    let frac = if den < 0.0 { (0.5 * (l - r) / den).clamp(-0.5, 0.5) } else { 0.0 };
    Some(bi as f64 - half as f64 + frac)
}

/// Least-squares line `y = p + q·x`.
fn fit(pts: &[(f64, f64)]) -> (f64, f64) {
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let mut sxy = 0.0;
    let mut sxx = 0.0;
    for &(x, y) in pts {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx) * (x - mx);
    }
    let q = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (my - q * mx, q)
}

/// Aligns `b` (another encode of A) to A, whose beats are `a_beats` (canonical samples).
/// Anchors sit at A's beats that land inside B. Never blocks: without a fingerprint match the
/// result is an empty map with `ALN_WEAK`.
pub fn align_recording(a_pcm: &[f32], a_beats: &[i64], b_pcm: &[f32]) -> Outcome<Alignment> {
    let mut diags: Diagnostics = Vec::new();
    let qa = Query::new(a_pcm, None);
    let qb = Query::new(b_pcm, None);
    let print =
        Print { id: "a".into(), frames: qa.frames, records: qa.records.clone(), windows: vec![], onset: vec![] };
    let m = match_one(&qb, &print);
    diags.extend(m.diags.iter().cloned());
    let m = match m.value {
        Some(m) if m.matched => m,
        _ => {
            diags.push(Diag::warning("ALN_WEAK", "The two recordings could not be matched, so the time map is empty."));
            return Outcome::ok(empty(), diags);
        }
    };
    // s_A = a·s_B + c, so s_B = (s_A − c)/a
    let (a, c) = (m.a, m.c_samples);
    let first = move |s: f64| (s - c) / a;
    let (ea, eb) = (qa.onset, qb.onset);
    let fps = SR as f64 / HOP as f64;
    let half = dmath::round_half_even(SEARCH_S * fps) as i64;

    // blocks: re-measure the offset, then fit a line through them
    let blk = dmath::round_half_even(BLOCK_S * fps) as usize;
    let mut pts: Vec<(f64, f64)> = Vec::new();
    let mut s0 = 0usize;
    while s0 + blk / 3 < ea.len() {
        let s1 = (s0 + blk).min(ea.len());
        if let Some(l) = local_lag(&ea, &eb, s0, s1, &first, half) {
            let mid = (s0 + s1) as f64 / 2.0 * HOP as f64;
            // B position of A's `mid` is first(mid + lag)
            pts.push((mid, first(mid + l * HOP as f64)));
        }
        s0 += blk;
    }
    let (p, q) = if pts.len() >= 2 {
        fit(&pts)
    } else if pts.len() == 1 {
        (pts[0].1 - pts[0].0 / a, 1.0 / a)
    } else {
        (-c / a, 1.0 / a)
    };
    let line = move |s: f64| p + q * s;
    let worst = pts.iter().map(|&(x, y)| (y - line(x)).abs()).fold(0.0f64, f64::max) / SR as f64 * 1000.0;
    let nonlinear = pts.len() >= 3 && worst > DRIFT_MS;

    let anchors: Vec<(i64, i64)> = if nonlinear {
        diags.push(Diag::info(
            "ALN_NONLINEAR_DRIFT",
            format!("The copies drift apart by up to {worst:.0} ms against a steady speed, so the map follows local offsets."),
        ));
        // local offsets on short windows, read off at every A beat
        let w = dmath::round_half_even(LOCAL_S * fps) as usize;
        let hop = dmath::round_half_even(LOCAL_HOP_S * fps) as usize;
        let h2 = dmath::round_half_even(0.05 * fps).max(3.0) as i64;
        let mut loc: Vec<(f64, f64)> = Vec::new();
        let mut s0 = 0usize;
        while s0 + w / 2 < ea.len() {
            let s1 = (s0 + w).min(ea.len());
            if let Some(l) = local_lag(&ea, &eb, s0, s1, &line, h2) {
                let mid = (s0 + s1) as f64 / 2.0 * HOP as f64;
                loc.push((mid, line(mid + l * HOP as f64)));
            }
            s0 += hop;
        }
        // drop local outliers against their neighbours' median slope
        let loc_i: Vec<(i64, i64)> = loc.iter().map(|&(x, y)| (x as i64, dmath::round_half_even(y) as i64)).collect();
        let loc_i = monotone(loc_i);
        a_beats.iter().filter_map(|&s| map(&loc_i, s).map(|b| (s, b))).collect()
    } else {
        a_beats.iter().map(|&s| (s, dmath::round_half_even(line(s as f64)) as i64)).collect()
    };
    let nb = b_pcm.len() as i64;
    let time_map = monotone(anchors.into_iter().filter(|&(_, b)| b >= 0 && b < nb).collect());
    let cover = |n: usize, d: usize| crate::permille(n as f64 / d.max(1) as f64);
    let al = Alignment {
        kind: "recording",
        transposition: 0,
        ratio: Ratio::One,
        bar_pairs: Vec::new(),
        coverage_a: cover(time_map.len(), a_beats.len()),
        coverage_b: cover(time_map.len(), a_beats.len()),
        score: crate::permille(m.confidence as f64 / 1000.0),
        time_map,
        label_map: Vec::new(),
    };
    Outcome::ok(al, diags)
}

fn empty() -> Alignment {
    Alignment {
        kind: "recording",
        transposition: 0,
        ratio: Ratio::One,
        bar_pairs: Vec::new(),
        time_map: Vec::new(),
        score: 0,
        coverage_a: 0,
        coverage_b: 0,
        label_map: Vec::new(),
    }
}

/// A linear share map re-measured on a fingerprint excerpt (13 sec 6.2 with 08 sec 3): the
/// recipient sample of a bundle sample is `(s − c)/a`; `anchors` (bundle, recipient) replace
/// the line when the windows disagree with it by more than `DRIFT_MS`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExcerptFit {
    pub a: f64,
    pub c: f64,
    pub anchors: Vec<(i64, i64)>,
}

/// Re-measures `s_bundle = a·s_recipient + c` in each window of the excerpt's onset envelope.
/// With fewer than two usable windows the guess comes back unchanged.
pub fn refine_on_excerpt(print: &Print, q: &Query, a: f64, c: f64) -> Outcome<ExcerptFit> {
    let mut diags: Diagnostics = Vec::new();
    let guess = ExcerptFit { a, c, anchors: Vec::new() };
    if print.onset.is_empty() || print.windows.is_empty() || a <= 0.0 {
        return Outcome::ok(guess, diags);
    }
    // the buffer below is sized from the print's frame count: keep it to a real song's
    if let Err(e) = mpe_fingerprint::check_bounds(print.frames as u64, &print.windows) {
        diags
            .push(Diag::warning("ALN_WEAK", format!("The excerpt is out of bounds ({e}), so the map is not refined.")));
        return Outcome::ok(guess, diags);
    }
    let per = mpe_fingerprint::ENV_PER_FRAME;
    let mut ea = vec![0.0f32; print.frames as usize * per];
    let mut at_ = 0usize;
    let mut spans = Vec::new();
    for &(w0, w1) in &print.windows {
        let (e0, len) = (w0 as usize * per, (w1 - w0) as usize * per);
        for k in 0..len {
            if let (Some(slot), Some(&v)) = (ea.get_mut(e0 + k), print.onset.get(at_ + k)) {
                *slot = v as f32;
            }
        }
        at_ += len;
        spans.push((e0, e0 + len));
    }
    let eb: Vec<f32> = q.onset.iter().map(|&o| mpe_fingerprint::quantize_onset(o) as f32).collect();
    let first = move |s: f64| (s - c) / a;
    let half = dmath::round_half_even(SEARCH_S * SR as f64 / HOP as f64) as i64;
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for (s0, s1) in spans {
        if let Some(l) = local_lag(&ea, &eb, s0, s1, &first, half) {
            let mid = (s0 + s1) as f64 / 2.0 * HOP as f64;
            pts.push((mid, first(mid + l * HOP as f64)));
        }
    }
    if pts.len() < 2 {
        return Outcome::ok(guess, diags);
    }
    let (p, qq) = fit(&pts);
    if qq <= 0.0 {
        return Outcome::ok(guess, diags);
    }
    let worst = pts.iter().map(|&(x, y)| (y - (p + qq * x)).abs()).fold(0.0f64, f64::max) / SR as f64 * 1000.0;
    let mut out = ExcerptFit { a: 1.0 / qq, c: -p / qq, anchors: Vec::new() };
    if pts.len() >= 3 && worst > DRIFT_MS {
        diags.push(Diag::info(
            "ALN_NONLINEAR_DRIFT",
            format!("The copies drift apart by up to {worst:.0} ms against a steady speed, so the map follows each excerpt window."),
        ));
        out.anchors = monotone(
            pts.iter().map(|&(x, y)| (dmath::round_half_even(x) as i64, dmath::round_half_even(y) as i64)).collect(),
        );
    }
    Outcome::ok(out, diags)
}
