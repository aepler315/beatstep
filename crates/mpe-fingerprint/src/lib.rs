//! Perceptual fingerprints (spec 07): landmark hashes, excerpts for share files, a local index,
//! matching with speed and sub-frame offset, and version features for live-vs-studio.

pub mod front;
pub mod selftest;
pub mod version;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use mpe_core::{content_id, dmath, Diag, Diagnostics, Outcome};
use serde_json::{json, Value};

pub const FINGERPRINT_VERSION: &str = "mpe-fingerprint/1.0.0";
pub const RATE: u32 = 11_025;
pub const FAN_OUT: usize = 6;
pub const ZONE_DT: (u32, u32) = (2, 63);
pub const ZONE_DF: u32 = 127;
/// Canonical samples per fingerprint frame.
pub const FRAME_SAMPLES: i64 = 512;
/// Onset-envelope frames per fingerprint frame.
pub const ENV_PER_FRAME: usize = 2;
/// Most fingerprint frames a print may claim: the 3-hour ingest limit (05 sec 2.5, with the
/// limit's whole-second rounding) in 512-sample frames. Anything longer cannot come from an
/// analysis, and a share that claims it would size buffers past the device's memory.
pub const MAX_FRAMES: u32 = ((3 * 3600 + 1) * mpe_core::SR / FRAME_SAMPLES) as u32 + 1;
/// Excerpt windows: 12 s at 15, 50 and 80 % of the song.
pub const WINDOW_FRAMES: u32 = 517;
pub const WINDOW_AT: [u32; 3] = [15, 50, 80];
/// Acceptance (07 sec 6.1).
pub const MIN_SCORE: u32 = 20;
pub const RATIO: u32 = 3;
pub const MIN_SHARE_PERMILLE: u64 = 20;
/// Speed fit band and re-run threshold (07 sec 6.2).
pub const FIT_BAND: i64 = 40;
pub const RERUN_PPM: i64 = 2000;
pub const LARGE_PPM: i64 = 200_000;
/// Refinement search (07 sec 6.3), in onset-envelope frames.
pub const REFINE_LAGS: i64 = 3;
/// Queries shorter than this (canonical samples, 5 s) get `FP_TOO_SHORT`.
pub const MIN_QUERY: usize = 5 * 22_050;

/// One landmark: `hash = f1 << 15 | f2 << 6 | dt`, anchor frame `t1`.
pub type Record = (u32, u32);

/// Landmarks from peaks (07 sec 4), sorted by `(hash, t1)`.
pub fn landmarks(peaks: &[(u32, u32)]) -> Vec<Record> {
    let mut out = Vec::with_capacity(peaks.len() * FAN_OUT);
    let mut start = 0;
    for (i, &(t1, f1)) in peaks.iter().enumerate() {
        while start < peaks.len() && peaks[start].0 < t1 + ZONE_DT.0 {
            start += 1;
        }
        let _ = i;
        let mut k = 0;
        let mut j = start;
        while j < peaks.len() && k < FAN_OUT {
            let (t2, f2) = peaks[j];
            if t2 - t1 > ZONE_DT.1 {
                break;
            }
            if f2.abs_diff(f1) <= ZONE_DF {
                out.push(((f1 & 0x1FF) << 15 | (f2 & 0x1FF) << 6 | (t2 - t1), t1));
                k += 1;
            }
            j += 1;
        }
    }
    out.sort_unstable();
    out
}

/// Peaks of mono canonical audio, and the number of fingerprint frames.
pub fn peaks(pcm: &[f32]) -> (Vec<(u32, u32)>, u32) {
    let y = front::decimate(pcm);
    let (nf, spec) = front::spectrogram(&y);
    (front::peaks(nf, &spec), nf as u32)
}

/// Records of mono canonical audio, and the number of fingerprint frames.
pub fn records(pcm: &[f32]) -> (Vec<Record>, u32) {
    let (p, nf) = peaks(pcm);
    (landmarks(&p), nf)
}

/// Landmarks of a query heard at `speed` (1.02: 2 % fast), mapped back to the original's
/// frequency and time scale: `f / speed`, `dt · speed`. Anchor times stay the query's.
pub fn landmarks_at_speed(peaks: &[(u32, u32)], speed: f64) -> Vec<Record> {
    landmarks_scaled(peaks, speed, speed)
}

/// Landmarks with frequencies divided by `f_div` and pair gaps multiplied by `t_mul`. A
/// resampled copy scales both; a different song at another tempo only the gaps.
pub fn landmarks_scaled(peaks: &[(u32, u32)], f_div: f64, t_mul: f64) -> Vec<Record> {
    let (speed, f_div) = (t_mul, f_div);
    let mut out = Vec::with_capacity(peaks.len() * FAN_OUT);
    let mut start = 0;
    let bin = |f: u32| (dmath::round_half_even(f as f64 / f_div) as i64).clamp(0, 0x1FF) as u32;
    for &(t1, f1) in peaks {
        while start < peaks.len() && peaks[start].0 < t1 + ZONE_DT.0 {
            start += 1;
        }
        let mut k = 0;
        let mut j = start;
        while j < peaks.len() && k < FAN_OUT {
            let (t2, f2) = peaks[j];
            if t2 - t1 > ZONE_DT.1 {
                break;
            }
            if f2.abs_diff(f1) <= ZONE_DF {
                let dt = (dmath::round_half_even((t2 - t1) as f64 * speed) as i64).clamp(0, 63) as u32;
                out.push((bin(f1) << 15 | bin(f2) << 6 | dt, t1));
                k += 1;
            }
            j += 1;
        }
    }
    out.sort_unstable();
    out
}

/// Speeds tried when the plain match fails (07 sec 6.2 extension, SPEC-NOTES).
pub const SPEED_GRID: [f64; 16] =
    [1.005, 0.995, 1.01, 0.99, 1.015, 0.985, 1.02, 0.98, 1.025, 0.975, 1.03, 0.97, 1.04, 0.96, 1.05, 0.95];

pub fn pack(r: &[Record]) -> String {
    let mut b = Vec::with_capacity(r.len() * 8);
    for &(h, t) in r {
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&t.to_le_bytes());
    }
    STANDARD.encode(b)
}

pub fn unpack(s: &str) -> Result<Vec<Record>, String> {
    let b = STANDARD.decode(s.as_bytes()).map_err(|_| "packed is not valid base64".to_string())?;
    if b.len() % 8 != 0 {
        return Err("packed is not a whole number of records".into());
    }
    let mut r: Vec<Record> = b
        .chunks_exact(8)
        .map(|c| (u32::from_le_bytes([c[0], c[1], c[2], c[3]]), u32::from_le_bytes([c[4], c[5], c[6], c[7]])))
        .collect();
    if r.windows(2).any(|w| w[0] > w[1]) {
        r.sort_unstable();
    }
    Ok(r)
}

fn params() -> Value {
    json!({"rate": RATE, "n_fft": front::N_FFT, "hop": front::HOP, "fan_out": FAN_OUT, "peaks_per_second": 32})
}

/// The full `FingerprintArtifact` of canonical audio.
pub fn artifact(r: &[Record], frames: u32, audio: Option<&Value>) -> Value {
    let mut v = json!({
        "schema": "mpe.fingerprint/1", "version": FINGERPRINT_VERSION, "params": params(),
        "frames": frames, "count": r.len(), "packed": pack(r),
    });
    if let Some(a) = audio {
        v["audio"] = a.clone();
    }
    v["id"] = content_id(&v).unwrap_or_default().into();
    v
}

/// Excerpt windows `[start, end)` in fingerprint frames (07 sec 4).
pub fn windows(frames: u32) -> Vec<(u32, u32)> {
    WINDOW_AT
        .iter()
        .map(|&p| {
            let s = (frames as u64 * p as u64 / 100) as u32;
            let e = (s + WINDOW_FRAMES).min(frames);
            (e.saturating_sub(WINDOW_FRAMES), e)
        })
        .collect()
}

/// `u8 = clamp(round(O·170), 0, 255)`.
pub fn quantize_onset(o: f32) -> u8 {
    dmath::round_half_evenf(o * 170.0).clamp(0.0, 255.0) as u8
}

/// The excerpt artifact: records inside the windows and the onset envelope `onset` (86.13 fps)
/// over the same windows.
pub fn excerpt(r: &[Record], frames: u32, onset: &[f32], audio: Option<&Value>) -> Value {
    let w = windows(frames);
    let keep: Vec<Record> = r.iter().copied().filter(|&(_, t)| w.iter().any(|&(a, b)| t >= a && t < b)).collect();
    let mut env = Vec::new();
    for &(a, b) in &w {
        for m in (a as usize * ENV_PER_FRAME)..(b as usize * ENV_PER_FRAME) {
            env.push(onset.get(m).map(|&o| quantize_onset(o)).unwrap_or(0));
        }
    }
    let mut v = json!({
        "schema": "mpe.fingerprint/1", "version": FINGERPRINT_VERSION, "params": params(),
        "frames": frames, "count": keep.len(), "packed": pack(&keep),
        "windows": w.iter().map(|&(a, b)| json!([a, b])).collect::<Vec<_>>(),
        "onset_excerpt": STANDARD.encode(&env),
    });
    if let Some(a) = audio {
        v["audio"] = a.clone();
    }
    v["id"] = content_id(&v).unwrap_or_default().into();
    v
}

/// A parsed fingerprint (full or excerpt).
#[derive(Clone, Debug, Default)]
pub struct Print {
    pub id: String,
    pub frames: u32,
    pub records: Vec<Record>,
    pub windows: Vec<(u32, u32)>,
    pub onset: Vec<u8>,
}

impl Print {
    pub fn from_artifact(v: &Value) -> Result<Print, String> {
        if v["schema"] != "mpe.fingerprint/1" {
            return Err("not a mpe.fingerprint/1 artifact".into());
        }
        let records = unpack(v["packed"].as_str().ok_or("packed is missing")?)?;
        let frames = v["frames"].as_u64().ok_or("frames is missing")?;
        let windows: Vec<(u32, u32)> = v["windows"]
            .as_array()
            .map(|a| a.iter().filter_map(|w| Some((w[0].as_u64()? as u32, w[1].as_u64()? as u32))).collect())
            .unwrap_or_default();
        check_bounds(frames, &windows)?;
        let frames = frames as u32;
        // a match's offset is `td − tq` frames, so an anchor past the song would put the
        // recipient's audio that far into it (and the player would pad that much silence)
        if let Some(&(_, t)) = records.iter().find(|&&(_, t)| t >= frames) {
            return Err(format!("a record's anchor frame {t} is past the song's {frames} frames"));
        }
        let onset = match v["onset_excerpt"].as_str() {
            Some(s) => STANDARD.decode(s.as_bytes()).map_err(|_| "onset_excerpt is not valid base64".to_string())?,
            None => Vec::new(),
        };
        // in u64: the product could overflow a 32-bit usize (wasm32)
        let want: u64 = windows.iter().map(|&(a, b)| (b - a) as u64 * ENV_PER_FRAME as u64).sum();
        if !onset.is_empty() && onset.len() as u64 != want {
            return Err(format!("onset_excerpt holds {} frames, the windows need {want}", onset.len()));
        }
        Ok(Print { id: v["id"].as_str().unwrap_or("").to_string(), frames, records, windows, onset })
    }
}

/// `frames` within `MAX_FRAMES` and every window `[start, end)` inside `0..=frames`: the
/// bounds that buffers sized from a print rely on (a tampered share can claim anything).
pub fn check_bounds(frames: u64, windows: &[(u32, u32)]) -> Result<(), String> {
    if frames > MAX_FRAMES as u64 {
        return Err(format!("frames is {frames}, more than a 3-hour song ({MAX_FRAMES})"));
    }
    match windows.iter().find(|&&(a, b)| a > b || b as u64 > frames) {
        Some(&(a, b)) => Err(format!("window [{a}, {b}) is reversed or not inside the {frames} frames")),
        None => Ok(()),
    }
}

/// Everything a query needs: its records, frame count and onset envelope.
pub struct Query {
    pub peaks: Vec<(u32, u32)>,
    pub records: Vec<Record>,
    pub frames: u32,
    pub onset: Vec<f32>,
    pub samples: usize,
}

impl Query {
    /// From canonical audio; `onset` is the 05 sec 4 envelope when already computed.
    pub fn new(pcm: &[f32], onset: Option<Vec<f32>>) -> Query {
        let (peaks, frames) = peaks(pcm);
        let records = landmarks(&peaks);
        let onset = onset.unwrap_or_else(|| mpe_beat::frontend::analyze(pcm).onset);
        Query { peaks, records, frames, onset, samples: pcm.len() }
    }
}

/// Coarse histogram score for one candidate: `(score, offset)` over pairs `(tq, td)`, with
/// `tq` optionally rescaled by `a`.
fn coarse(pairs: &[(u32, u32)], a: f64) -> (u32, i64) {
    if pairs.is_empty() {
        return (0, 0);
    }
    let mut d: Vec<i64> = pairs
        .iter()
        .map(|&(tq, td)| td as i64 - if a == 1.0 { tq as i64 } else { dmath::round_half_even(a * tq as f64) as i64 })
        .collect();
    d.sort_unstable();
    // runs of equal Δ
    let mut runs: Vec<(i64, u32)> = Vec::new();
    for x in d {
        match runs.last_mut() {
            Some(r) if r.0 == x => r.1 += 1,
            _ => runs.push((x, 1)),
        }
    }
    let at = |x: i64| -> u32 {
        match runs.binary_search_by_key(&x, |r| r.0) {
            Ok(i) => runs[i].1,
            Err(_) => 0,
        }
    };
    let mut best = (0u32, 0i64);
    // candidate centers: every Δ with a count, and its neighbours
    let mut centers: Vec<i64> = runs.iter().flat_map(|r| [r.0 - 1, r.0, r.0 + 1]).collect();
    centers.sort_unstable();
    centers.dedup();
    for c in centers {
        let s = at(c - 1) + at(c) + at(c + 1);
        if s > best.0 {
            best = (s, c);
        }
    }
    best
}

/// Least-squares `td = a·tq + c` over pairs near the line `td = a0·tq + off`.
fn fit(pairs: &[(u32, u32)], a0: f64, off: i64) -> Option<(f64, f64, usize)> {
    let mut sel: Vec<(f64, f64)> = pairs
        .iter()
        .filter(|&&(tq, td)| {
            let pred = if a0 == 1.0 { tq as i64 } else { dmath::round_half_even(a0 * tq as f64) as i64 };
            (td as i64 - pred - off).abs() <= FIT_BAND
        })
        .map(|&(tq, td)| (tq as f64, td as f64))
        .collect();
    sel.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let n = sel.len();
    if n < 2 {
        return None;
    }
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    for &(x, y) in &sel {
        sx += x;
        sy += y;
    }
    let (mx, my) = (sx / n as f64, sy / n as f64);
    let (mut sxx, mut sxy) = (0.0f64, 0.0f64);
    for &(x, y) in &sel {
        sxx += (x - mx) * (x - mx);
        sxy += (x - mx) * (y - my);
    }
    if sxx <= 0.0 {
        return None;
    }
    let a = sxy / sxx;
    Some((a, my - a * mx, n))
}

/// `fit`, then a second fit over pairs within `TRIM` frames of the first line, so stray
/// hash collisions inside the band do not tilt it.
fn fit_trimmed(pairs: &[(u32, u32)], a0: f64, off: i64) -> Option<(f64, f64, usize)> {
    let (a, c, n) = fit(pairs, a0, off)?;
    let near: Vec<(u32, u32)> =
        pairs.iter().copied().filter(|&(tq, td)| (td as f64 - (a * tq as f64 + c)).abs() <= TRIM).collect();
    match lsq(&near) {
        Some((a2, c2)) if near.len() >= 8 => Some((a2, c2, near.len())),
        _ => Some((a, c, n)),
    }
}

/// Residual band for the second fit, in frames.
pub const TRIM: f64 = 2.0;

fn lsq(p: &[(u32, u32)]) -> Option<(f64, f64)> {
    let mut sel: Vec<(f64, f64)> = p.iter().map(|&(x, y)| (x as f64, y as f64)).collect();
    sel.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let n = sel.len() as f64;
    if sel.len() < 2 {
        return None;
    }
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    for &(x, y) in &sel {
        sx += x;
        sy += y;
    }
    let (mx, my) = (sx / n, sy / n);
    let (mut sxx, mut sxy) = (0.0f64, 0.0f64);
    for &(x, y) in &sel {
        sxx += (x - mx) * (x - mx);
        sxy += (x - mx) * (y - my);
    }
    if sxx <= 0.0 {
        return None;
    }
    let a = sxy / sxx;
    Some((a, my - a * mx))
}

/// Most matched pairs one comparison may make (32 MiB of pairs). A real query against an
/// excerpt makes tens of thousands; a share whose excerpt repeats one hash many times could
/// make billions (SPEC-NOTES).
pub const MAX_PAIRS: u64 = 1 << 22;

/// How many pairs `pairs` would make, counted without allocating; stops counting past `limit`.
pub fn pair_count(q: &[Record], d: &[Record], limit: u64) -> u64 {
    let mut n = 0u64;
    merge_runs(q, d, |qr, dr| {
        n = n.saturating_add(qr.len() as u64 * dr.len() as u64);
        n <= limit
    });
    n
}

/// Runs of equal hash present in both sorted lists, in hash order, until `f` returns false.
fn merge_runs(q: &[Record], d: &[Record], mut f: impl FnMut(&[Record], &[Record]) -> bool) {
    let (mut i, mut j) = (0, 0);
    while i < q.len() && j < d.len() {
        let h = q[i].0;
        if d[j].0 < h {
            j += 1;
            continue;
        }
        if d[j].0 > h {
            i += 1;
            continue;
        }
        let (i0, j0) = (i, j);
        while j < d.len() && d[j].0 == h {
            j += 1;
        }
        while i < q.len() && q[i].0 == h {
            i += 1;
        }
        if !f(&q[i0..i], &d[j0..j]) {
            return;
        }
    }
}

/// Matched pairs `(tq, td)` between a query and one candidate's sorted records, or `None` when
/// there would be more than `MAX_PAIRS` (nothing is allocated then).
pub fn pairs(q: &[Record], d: &[Record]) -> Option<Vec<(u32, u32)>> {
    let n = pair_count(q, d, MAX_PAIRS);
    if n > MAX_PAIRS {
        return None;
    }
    let mut out = Vec::with_capacity(n as usize);
    merge_runs(q, d, |qr, dr| {
        for a in qr {
            for e in dr {
                out.push((a.1, e.1));
            }
        }
        true
    });
    Some(out)
}

/// `pairs`, empty past the budget, which `over` records.
fn pairs_or_skip(q: &[Record], d: &[Record], over: &core::cell::Cell<bool>) -> Vec<(u32, u32)> {
    pairs(q, d).unwrap_or_else(|| {
        over.set(true);
        Vec::new()
    })
}

/// Score, offset (frames) and speed of a query against one candidate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coarse {
    pub score: u32,
    pub offset_frames: i64,
    /// Slope and intercept of `td = a·tq + c` (frames), when a fit was possible.
    pub a: f64,
    pub c: f64,
    pub speed_ppm: i64,
}

/// Coarse match of two record lists; a comparison past `MAX_PAIRS` scores 0.
pub fn coarse_match(q: &[Record], d: &[Record]) -> Coarse {
    coarse_pairs(&pairs(q, d).unwrap_or_default())
}

/// Coarse score, offset and speed (with one re-run past 2000 ppm) from matched pairs.
pub fn coarse_pairs(p: &[(u32, u32)]) -> Coarse {
    coarse_pairs_at(p, 1.0)
}

/// As `coarse_pairs`, with the histogram of `td − a0·tq` (the speed search's hypothesis).
pub fn coarse_pairs_at(p: &[(u32, u32)], a0: f64) -> Coarse {
    let (score, off) = coarse(p, a0);
    let mut r = Coarse { score, offset_frames: off, a: a0, c: off as f64, speed_ppm: 0 };
    if score == 0 {
        return r;
    }
    if let Some((a, c, _)) = fit_trimmed(p, a0, off) {
        let ppm = dmath::round_half_even((a - a0) * 1e6) as i64;
        let (mut a, mut c) = (a, c);
        if ppm.abs() > RERUN_PPM {
            let (s2, off2) = coarse(p, a);
            if let Some((a2, c2, _)) = fit_trimmed(p, a, off2) {
                a = a2;
                c = c2;
                r.score = r.score.max(s2);
            }
        }
        r.a = a;
        r.c = c;
        r.speed_ppm = dmath::round_half_even((a - 1.0) * 1e6) as i64;
    }
    r
}

/// The `MatchResult` (07 sec 6.4), with diagnostics.
#[derive(Clone, Debug, Default)]
pub struct MatchResult {
    pub matched: bool,
    pub candidate: Option<String>,
    pub score: u32,
    pub second_score: u32,
    pub offset_samples: i64,
    pub speed_ppm: i64,
    pub confidence: u16,
    /// `s_candidate = a·s_query + c`, canonical samples, from the speed fit.
    pub a: f64,
    pub c_samples: f64,
}

impl MatchResult {
    pub fn to_json(&self) -> Value {
        json!({
            "schema": "mpe.match/1", "matched": self.matched, "candidate": self.candidate,
            "score": self.score, "second_score": self.second_score, "offset_samples": self.offset_samples,
            "speed_ppm": self.speed_ppm.clamp(-LARGE_PPM, LARGE_PPM), "confidence": self.confidence,
        })
    }
}

/// `nq` is the smaller of the two prints' record counts (SPEC-NOTES: an excerpt holds about
/// a quarter of a song, so `|Q|` alone would reject a perfect match).
fn accept(best: u32, second: u32, nq: usize) -> bool {
    best >= MIN_SCORE && best >= RATIO * second && best as u64 * 1000 >= MIN_SHARE_PERMILLE * nq as u64
}

fn confidence(score: u32, nq: usize, diags: &mut Diagnostics) -> u16 {
    if nq == 0 {
        return 0;
    }
    mpe_core::quantize::quantize_permille((score as f64 / (0.05 * nq as f64)).min(1.0) as f32, 0.0, 1.0, diags)
}

fn finish(
    q: &Query,
    id: Option<String>,
    c: &Coarse,
    second: u32,
    d: Option<&Print>,
    nd: usize,
    diags: &mut Diagnostics,
) -> MatchResult {
    let nq = q.records.len().min(nd);
    let matched = accept(c.score, second, nq);
    let mut r = MatchResult {
        matched,
        candidate: if matched { id } else { None },
        score: c.score,
        second_score: second,
        offset_samples: c.offset_frames * FRAME_SAMPLES,
        speed_ppm: c.speed_ppm,
        confidence: confidence(c.score, nq, diags),
        a: c.a,
        c_samples: c.c * FRAME_SAMPLES as f64,
    };
    if q.samples < MIN_QUERY {
        diags.push(Diag::warning("FP_TOO_SHORT", "The query is shorter than 5 s, so the match is unreliable."));
    }
    if !matched {
        diags.push(Diag::warning("FP_NO_MATCH", "No matching recording was found."));
        return r;
    }
    if r.speed_ppm.abs() > 500 {
        // the offset at the query's start, from the speed fit (refinement assumes equal speed)
        r.offset_samples = dmath::round_half_even(r.c_samples) as i64;
    } else if let Some(d) = d {
        if let Some(off) = refine(q, d, c.offset_frames) {
            r.offset_samples = off;
        }
    }
    if r.confidence < 400 {
        diags.push(Diag::warning("FP_WEAK_MATCH", "The match is weak; check that this is the same recording."));
    }
    if r.speed_ppm.abs() > LARGE_PPM {
        diags.push(Diag::warning("FP_LARGE_SPEED_CHANGE", "The speed differs by more than 20 %."));
    }
    r
}

/// Match a query against one candidate (a share's excerpt), with offset refinement.
pub fn match_one(q: &Query, d: &Print) -> Outcome<MatchResult> {
    let mut diags = Vec::new();
    let nd = d.records.len();
    // a comparison past the pair budget scores 0 and is reported once
    let over = core::cell::Cell::new(false);
    let mut c = coarse_pairs(&pairs_or_skip(&q.records, &d.records, &over));
    if !accept(c.score, 0, q.records.len().min(nd)) || c.speed_ppm.abs() > RERUN_PPM {
        // speed search: rescale the query's landmarks and keep the best
        for &sp in &SPEED_GRID {
            let r = landmarks_at_speed(&q.peaks, sp);
            let t = coarse_pairs_at(&pairs_or_skip(&r, &d.records, &over), sp);
            if t.score > c.score {
                c = t;
            }
        }
    }
    let mut r = finish(q, Some(d.id.clone()), &c, 0, Some(d), nd, &mut diags);
    if r.matched && r.speed_ppm.abs() > RERUN_PPM {
        let sc = |f: f64, t: f64| {
            coarse_pairs_at(&pairs_or_skip(&landmarks_scaled(&q.peaks, f, t), &d.records, &over), t).score
        };
        let (full, tempo) = check_speeds(r.a).fold((0, 0), |(f, t), sp| (f.max(sc(sp, sp)), t.max(sc(1.0, sp))));
        tempo_only(&mut r, full, tempo, &mut diags);
    }
    if over.get() {
        diags.push(Diag::warning(
            "FP_TOO_MANY_PAIRS",
            "The fingerprint repeats some landmarks too often to compare with this file; those comparisons were skipped.",
        ));
    }
    Outcome::ok(r, diags)
}

/// Speeds for the pitch check: the fit, equal speed and the whole grid, since a short query's
/// fit can be off either way.
fn check_speeds(a: f64) -> impl Iterator<Item = f64> {
    [a, 1.0].into_iter().chain(SPEED_GRID)
}

/// A changed speed moves pitch with tempo. When the query's landmarks agree better with the
/// candidate rescaled in time alone than in time and pitch, the "match" is another recording
/// at a nearby tempo that shares sounds or a loop (SPEC-NOTES), and it is rejected.
fn tempo_only(r: &mut MatchResult, full: u32, tempo: u32, diags: &mut Diagnostics) {
    if tempo > full {
        r.matched = false;
        r.candidate = None;
        diags.push(Diag::warning(
            "FP_NO_MATCH",
            "Only the rhythm lines up at another tempo, so this is treated as a different recording.",
        ));
    }
}

/// Offset refinement (07 sec 6.3) from the excerpt's onset envelope; `None` without one.
pub fn refine(q: &Query, d: &Print, offset_frames: i64) -> Option<i64> {
    if d.onset.is_empty() || d.windows.is_empty() {
        return None;
    }
    let base = offset_frames * ENV_PER_FRAME as i64;
    let oq: Vec<f64> = q.onset.iter().map(|&o| quantize_onset(o) as f64).collect();
    let nl = (2 * REFINE_LAGS + 1) as usize;
    let mut curve = vec![0.0f64; nl];
    let mut at = 0usize;
    for &(a, b) in &d.windows {
        let len = (b - a) as usize * ENV_PER_FRAME;
        let e: Vec<f64> = d.onset[at..at + len].iter().map(|&x| x as f64).collect();
        at += len;
        let m0 = a as i64 * ENV_PER_FRAME as i64;
        let me = mean(&e);
        for (li, slot) in curve.iter_mut().enumerate() {
            let lag = base + li as i64 - REFINE_LAGS;
            let seg: Vec<f64> = (0..len)
                .map(|k| {
                    let m = m0 + k as i64 - lag;
                    if m >= 0 && (m as usize) < oq.len() {
                        oq[m as usize]
                    } else {
                        0.0
                    }
                })
                .collect();
            let ms = mean(&seg);
            let mut s = 0.0f64;
            for k in 0..len {
                s += (e[k] - me) * (seg[k] - ms);
            }
            *slot += s;
        }
    }
    let mut bi = 0usize;
    for i in 1..nl {
        if curve[i] > curve[bi] {
            bi = i;
        }
    }
    if curve[bi] <= 0.0 {
        return None;
    }
    let mut frac = 0.0f64;
    if bi > 0 && bi + 1 < nl {
        let (l, c, r) = (curve[bi - 1], curve[bi], curve[bi + 1]);
        let den = l - 2.0 * c + r;
        if den < 0.0 {
            frac = (0.5 * (l - r) / den).clamp(-0.5, 0.5);
        }
    }
    let lag = (base + bi as i64 - REFINE_LAGS) as f64 + frac;
    Some(dmath::round_half_even(lag * 256.0) as i64)
}

fn mean(x: &[f64]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let mut s = 0.0;
    for &v in x {
        s += v;
    }
    s / x.len() as f64
}

/// `(score, song, offset)` of one candidate, best first.
type Scored = (u32, u32, i64);
/// `(song, query frame, candidate frame)` of one hash hit.
type Hit = (u32, u32, u32);

/// The local index (07 sec 5): every record of every song, sorted by `(hash, song, t1)`.
#[derive(Default, Clone)]
pub struct Index {
    ids: Vec<String>,
    frames: Vec<u32>,
    counts: Vec<usize>,
    entries: Vec<(u32, u32, u32)>,
    sorted: bool,
}

impl Index {
    pub fn new() -> Index {
        Index::default()
    }
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    pub fn insert(&mut self, id: &str, records: &[Record], frames: u32) {
        let s = self.ids.len() as u32;
        self.ids.push(id.to_string());
        self.frames.push(frames);
        self.counts.push(records.len());
        self.entries.extend(records.iter().map(|&(h, t)| (h, s, t)));
        self.sorted = false;
    }
    fn ready(&mut self) {
        if !self.sorted {
            self.entries.sort_unstable();
            self.sorted = true;
        }
    }

    /// `(score, song, offset)` for every song that shares a hash with `records`, best first,
    /// and the hits `(song, tq, td)`.
    fn score(&self, records: &[Record], a0: f64) -> (Vec<Scored>, Vec<Hit>) {
        let mut hits: Vec<(u32, u32, u32)> = Vec::new();
        for &(h, tq) in records {
            let lo = self.entries.partition_point(|e| e.0 < h);
            for e in self.entries[lo..].iter().take_while(|e| e.0 == h) {
                hits.push((e.1, tq, e.2));
            }
        }
        hits.sort_unstable();
        let mut scored = Vec::new();
        let mut i = 0;
        while i < hits.len() {
            let s = hits[i].0;
            let mut j = i;
            while j < hits.len() && hits[j].0 == s {
                j += 1;
            }
            let p: Vec<(u32, u32)> = hits[i..j].iter().map(|h| (h.1, h.2)).collect();
            let (score, off) = coarse(&p, a0);
            scored.push((score, s, off));
            i = j;
        }
        // best score, then lowest song index
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        (scored, hits)
    }

    /// Best candidate for a query (no refinement: the index holds no onset envelopes). When the
    /// plain lookup finds no acceptable match, the query's landmarks are rescaled over the speed
    /// grid and the best accepted result wins (SPEC-NOTES).
    pub fn lookup(&mut self, q: &Query) -> Outcome<MatchResult> {
        self.ready();
        let mut diags = Vec::new();
        let ok = |sc: &[(u32, u32, i64)], counts: &[usize], nq: usize| {
            sc.first().is_some_and(|b| accept(b.0, sc.get(1).map(|s| s.0).unwrap_or(0), nq.min(counts[b.1 as usize])))
        };
        let (mut scored, mut hits) = self.score(&q.records, 1.0);
        let mut a0 = 1.0;
        let mut accepted = ok(&scored, &self.counts, q.records.len());
        if !accepted {
            for &sp in &SPEED_GRID {
                let r = landmarks_at_speed(&q.peaks, sp);
                let (s2, h2) = self.score(&r, sp);
                if !ok(&s2, &self.counts, r.len()) {
                    continue;
                }
                // an accepted hypothesis replaces the rejected plain result whatever its raw
                // score; among accepted ones the higher score wins
                let better = !accepted || s2.first().map(|a| a.0) > scored.first().map(|b| b.0);
                if better {
                    scored = s2;
                    hits = h2;
                    a0 = sp;
                    accepted = true;
                }
            }
        }
        let second = scored.get(1).map(|s| s.0).unwrap_or(0);
        let Some(&(_, s, _)) = scored.first() else {
            let r = finish(q, None, &Coarse::default(), 0, None, q.records.len(), &mut diags);
            return Outcome::ok(r, diags);
        };
        // speed for the winner
        let p: Vec<(u32, u32)> = hits.iter().filter(|h| h.0 == s).map(|h| (h.1, h.2)).collect();
        let c = coarse_pairs_at(&p, a0);
        let nd = self.counts[s as usize];
        let r = finish(q, Some(self.ids[s as usize].clone()), &c, second, None, nd, &mut diags);
        let mut r = r;
        if r.matched && r.speed_ppm.abs() > RERUN_PPM {
            let sc = |f: f64, t: f64| {
                self.score(&landmarks_scaled(&q.peaks, f, t), t).0.iter().find(|x| x.1 == s).map(|x| x.0).unwrap_or(0)
            };
            let (full, tempo) = check_speeds(r.a).fold((0, 0), |(f, t), sp| (f.max(sc(sp, sp)), t.max(sc(1.0, sp))));
            tempo_only(&mut r, full, tempo, &mut diags);
        }
        Outcome::ok(r, diags)
    }
}
