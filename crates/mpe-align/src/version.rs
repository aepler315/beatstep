//! Version alignment, BAHA (spec 08 sec 4): bar-level semi-global alignment with phrase gaps
//! between a live take (A) and the studio recording (B), or any two versions of a song.

use crate::{monotone, permille, Alignment, Ratio};
use mpe_core::{dmath, Diag, Diagnostics, Outcome};
use mpe_fingerprint::version::{oti, VersionFeatures, N_MFCC};
use serde_json::Value;

/// Gap open and extend (sec 4.3).
pub const GO: f32 = 1.2;
pub const GE: f32 = 0.15;
/// Discount on opening a gap at a phrase start (sec 4.3).
pub const PHRASE_DISCOUNT: f32 = 0.3;
/// Subtracted from every match cost in the recursion, so a good match is worth taking over
/// free end gaps (SPEC-NOTES: with end gaps free and costs ≥ 0 the empty alignment would win).
pub const MATCH_BONUS: f32 = 0.5;
/// Cost of each bar left over at either end. The spec has end gaps free; a small charge keeps
/// the aligner from dropping a song's tail to save a gap in the middle (SPEC-NOTES).
pub const END_GAP: f32 = 0.15;
/// Feature weights (sec 4.2).
pub const W_CHROMA: f64 = 0.6;
pub const W_TIMBRE: f64 = 0.25;
pub const W_ENERGY: f64 = 0.15;
/// 1:1 is kept when within this share of the best ratio (sec 4.1).
pub const RATIO_PREFER: f64 = 0.02;
/// `ALN_WEAK` below these (permille, sec 4.6).
pub const WEAK_SCORE: u16 = 500;
pub const WEAK_COVERAGE: u16 = 500;
/// The most cells, `(A units + 1) × (B units + 1)`, one alignment may use. Each costs about
/// 29 bytes (the match cost, five running costs and five tracebacks), so the cap holds a run
/// to about 116 MB: 1:1 fits two recordings of about 45 minutes each at 120 BPM in 4/4, and
/// 2:1, which doubles B's units, half that (SPEC-NOTES 92a).
pub const MAX_ALIGN_CELLS: usize = 4_000_000;

/// One side of a version alignment: its beats (canonical samples), bars as `(first_beat,
/// beats)`, and per bar whether it starts or ends a phrase and its section label.
#[derive(Clone, Debug, Default)]
pub struct Side {
    pub beats: Vec<i64>,
    pub bars: Vec<(usize, usize)>,
    pub phrase_start: Vec<bool>,
    pub phrase_end: Vec<bool>,
    pub labels: Vec<String>,
}

impl Side {
    /// From beats, bars, phrases `(start_bar, bars)` and sections `(start_phrase, phrases,
    /// label)`, as in the structure artifact.
    pub fn new(
        beats: Vec<i64>,
        bars: Vec<(usize, usize)>,
        phrases: &[(usize, usize)],
        sections: &[(usize, usize, String)],
    ) -> Side {
        let nb = bars.len();
        let mut phrase_start = vec![phrases.is_empty(); nb];
        let mut phrase_end = vec![phrases.is_empty(); nb];
        for &(s, n) in phrases {
            if s < nb {
                phrase_start[s] = true;
            }
            if n > 0 && s + n - 1 < nb {
                phrase_end[s + n - 1] = true;
            }
        }
        let mut labels = vec![String::new(); nb];
        for (sp, np, l) in sections {
            for p in phrases.iter().skip(*sp).take(*np) {
                for lb in labels.iter_mut().take((p.0 + p.1).min(nb)).skip(p.0) {
                    *lb = l.clone();
                }
            }
        }
        Side { beats, bars, phrase_start, phrase_end, labels }
    }

    /// From a beats artifact (`mpe.beats/1`) and a structure artifact (`mpe.structure/1`).
    pub fn from_artifacts(beats: &Value, structure: &Value) -> Result<Side, String> {
        let b: Vec<i64> =
            beats["beats"].as_array().ok_or("beats is missing")?.iter().filter_map(|x| x.as_i64()).collect();
        let num = |v: &Value, k: &str| v[k].as_u64().map(|x| x as usize).ok_or(format!("{k} is missing"));
        let bars = structure["bars"]
            .as_array()
            .ok_or("bars is missing")?
            .iter()
            .map(|x| Ok((num(x, "start_beat")?, num(x, "meter")?)))
            .collect::<Result<Vec<_>, String>>()?;
        let phrases = structure["phrases"]
            .as_array()
            .ok_or("phrases is missing")?
            .iter()
            .map(|x| Ok((num(x, "start_bar")?, num(x, "bars")?)))
            .collect::<Result<Vec<_>, String>>()?;
        let sections = structure["sections"]
            .as_array()
            .ok_or("sections is missing")?
            .iter()
            .map(|x| Ok((num(x, "start_phrase")?, num(x, "phrases")?, x["label"].as_str().unwrap_or("").to_string())))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Side::new(b, bars, &phrases, &sections))
    }
}

/// An aligned unit: a bar of A, or a bar, two merged bars or half a bar of B.
#[derive(Clone, Debug)]
struct Unit {
    first: usize,
    n: usize,
    start: bool,
    end: bool,
    /// The original bars it came from.
    orig: Vec<usize>,
}

/// Mean-free unit chroma, mean timbre and mean energy of a unit.
type Feat = ([f64; 12], [f64; N_MFCC], f64);

fn units_one(s: &Side) -> Vec<Unit> {
    s.bars
        .iter()
        .enumerate()
        .map(|(i, &(f, n))| Unit { first: f, n, start: s.phrase_start[i], end: s.phrase_end[i], orig: vec![i] })
        .collect()
}

/// B tracked at twice A's rate: pairs of bars merged, starting at `phase`.
fn units_merged(s: &Side, phase: usize) -> Vec<Unit> {
    let one = units_one(s);
    let mut out: Vec<Unit> = one.iter().take(phase).cloned().collect();
    let mut i = phase;
    while i < one.len() {
        if i + 1 < one.len() {
            let (x, y) = (&one[i], &one[i + 1]);
            out.push(Unit { first: x.first, n: x.n + y.n, start: x.start, end: y.end, orig: vec![i, i + 1] });
        } else {
            out.push(one[i].clone());
        }
        i += 2;
    }
    out
}

/// B tracked at half A's rate: every bar split in half.
fn units_split(s: &Side) -> Vec<Unit> {
    let mut out = Vec::new();
    for u in units_one(s) {
        if u.n >= 2 {
            let h = u.n.div_ceil(2);
            out.push(Unit { first: u.first, n: h, start: u.start, end: false, orig: u.orig.clone() });
            out.push(Unit { first: u.first + h, n: u.n - h, start: false, end: u.end, orig: u.orig });
        } else {
            out.push(u);
        }
    }
    out
}

fn feat(f: &VersionFeatures, u: &Unit, shift: i32) -> Feat {
    let k = shift.rem_euclid(12) as usize;
    let mut c = [0.0f64; 12];
    let mut t = [0.0f64; N_MFCC];
    let mut e = 0.0;
    let end = (u.first + u.n).min(f.chroma.len());
    let cnt = end.saturating_sub(u.first).max(1) as f64;
    for b in u.first..end {
        for (i, ci) in c.iter_mut().enumerate() {
            *ci += f.chroma[b][(i + k) % 12] as f64;
        }
        for (ti, &v) in t.iter_mut().zip(&f.timbre[b]) {
            *ti += v as f64 / 32.0;
        }
        e += f.energy[b] as f64;
    }
    let mean = c.iter().sum::<f64>() / 12.0;
    for v in c.iter_mut() {
        *v -= mean;
    }
    for v in t.iter_mut() {
        *v /= cnt;
    }
    (c, t, e / cnt)
}

fn cos(x: &[f64], y: &[f64]) -> f64 {
    let mut s = 0.0;
    let mut nx = 0.0;
    let mut ny = 0.0;
    for (a, b) in x.iter().zip(y) {
        s += a * b;
        nx += a * a;
        ny += b * b;
    }
    if nx > 0.0 && ny > 0.0 {
        s / dmath::sqrt(nx * ny)
    } else {
        0.0
    }
}

/// `c = 1 − sim` (sec 4.2).
fn cost(a: &Feat, b: &Feat) -> f32 {
    let sim = W_CHROMA * cos(&a.0, &b.0) + W_TIMBRE * cos(&a.1, &b.1) + W_ENERGY * (1.0 - (a.2 - b.2).abs() / 255.0);
    (1.0 - sim) as f32
}

const M: usize = 0;
const X: usize = 1;
const Y: usize = 2;
const PX: usize = 3;
const PY: usize = 4;
const START: u8 = 255;
const INF: f32 = f32::INFINITY;

/// One run of the phrase-aware Gotoh recursion; returns the path as `(a unit, b unit)` with
/// `None` for a gap, the objective and the summed match cost.
struct Path {
    pairs: Vec<(Option<usize>, Option<usize>)>,
    objective: f32,
    matched_cost: f32,
    matched: usize,
}

fn gotoh(ua: &[Unit], ub: &[Unit], c: &[Vec<f32>]) -> Path {
    let (n, m) = (ua.len(), ub.len());
    let w = m + 1;
    let idx = |i: usize, j: usize| i * w + j;
    let mut d = vec![[INF; 5]; (n + 1) * w];
    let mut bp = vec![[START; 5]; (n + 1) * w];
    for i in 0..=n {
        d[idx(i, 0)][M] = END_GAP * i as f32;
    }
    for j in 0..=m {
        d[idx(0, j)][M] = END_GAP * j as f32;
    }
    let pick = |cands: &[(usize, f32)]| -> (u8, f32) {
        let mut best = (START, INF);
        for &(s, v) in cands {
            if v < best.1 {
                best = (s as u8, v);
            }
        }
        best
    };
    for i in 1..=n {
        for j in 1..=m {
            // M: from (i−1, j−1); phrase gaps only when they closed a phrase
            let p = d[idx(i - 1, j - 1)];
            let px_ok = i >= 2 && ua[i - 2].end;
            let py_ok = j >= 2 && ub[j - 2].end;
            let (s, v) = pick(&[
                (M, p[M]),
                (X, p[X]),
                (Y, p[Y]),
                (PX, if px_ok { p[PX] } else { INF }),
                (PY, if py_ok { p[PY] } else { INF }),
            ]);
            d[idx(i, j)][M] = v + c[i - 1][j - 1] - MATCH_BONUS;
            bp[idx(i, j)][M] = s;
            // X: A bar i−1 against a gap
            let p = d[idx(i - 1, j)];
            let (s, v) = pick(&[(M, p[M] + GO), (X, p[X] + GE), (Y, p[Y] + GO)]);
            d[idx(i, j)][X] = v;
            bp[idx(i, j)][X] = s;
            // Y: B unit j−1 against a gap
            let p = d[idx(i, j - 1)];
            let (s, v) = pick(&[(M, p[M] + GO), (X, p[X] + GO), (Y, p[Y] + GE)]);
            d[idx(i, j)][Y] = v;
            bp[idx(i, j)][Y] = s;
            // PX: a phrase of A against a gap, entered at a phrase start
            let p = d[idx(i - 1, j)];
            let (s, v) = if ua[i - 1].start {
                let o = GO - PHRASE_DISCOUNT;
                let py_ok = j >= 1 && ub[j - 1].end;
                pick(&[
                    (M, p[M] + o),
                    (X, p[X] + o),
                    (Y, p[Y] + o),
                    (PX, p[PX] + GE),
                    (PY, if py_ok { p[PY] + o } else { INF }),
                ])
            } else {
                (PX as u8, p[PX] + GE)
            };
            d[idx(i, j)][PX] = v;
            bp[idx(i, j)][PX] = s;
            // PY: a phrase of B against a gap
            let p = d[idx(i, j - 1)];
            let (s, v) = if ub[j - 1].start {
                let o = GO - PHRASE_DISCOUNT;
                let px_ok = i >= 1 && ua[i - 1].end;
                pick(&[
                    (M, p[M] + o),
                    (X, p[X] + o),
                    (Y, p[Y] + o),
                    (PX, if px_ok { p[PX] + o } else { INF }),
                    (PY, p[PY] + GE),
                ])
            } else {
                (PY as u8, p[PY] + GE)
            };
            d[idx(i, j)][PY] = v;
            bp[idx(i, j)][PY] = s;
        }
    }
    // free end gaps: the best cell on the last row or column
    let mut end = (n, m, M, d[idx(n, m)][M]);
    let mut cells: Vec<(usize, usize)> = (0..=n).map(|i| (i, m)).collect();
    cells.extend((0..m).map(|j| (n, j)));
    for (i, j) in cells {
        for (s, &dv) in d[idx(i, j)].iter().enumerate() {
            let v = dv + END_GAP * ((n - i) + (m - j)) as f32;
            if v < end.3 {
                end = (i, j, s, v);
            }
        }
    }
    let (mut i, mut j, mut s, objective) = end;
    let mut rev: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    for b in (j..m).rev() {
        rev.push((None, Some(b)));
    }
    for a in (i..n).rev() {
        rev.push((Some(a), None));
    }
    let mut matched_cost = 0.0f32;
    let mut matched = 0usize;
    while i > 0 && j > 0 {
        let prev = bp[idx(i, j)][s];
        match s {
            M => {
                rev.push((Some(i - 1), Some(j - 1)));
                matched_cost += c[i - 1][j - 1];
                matched += 1;
                i -= 1;
                j -= 1;
            }
            X | PX => {
                rev.push((Some(i - 1), None));
                i -= 1;
            }
            _ => {
                rev.push((None, Some(j - 1)));
                j -= 1;
            }
        }
        if prev == START {
            break;
        }
        s = prev as usize;
    }
    for b in (0..j).rev() {
        rev.push((None, Some(b)));
    }
    for a in (0..i).rev() {
        rev.push((Some(a), None));
    }
    rev.reverse();
    Path { pairs: rev, objective, matched_cost, matched }
}

/// Pairs the beats of two matched units: by position for equal counts, every other beat for
/// a 2:1 count, otherwise by DTW on chroma (sec 4.4).
fn beat_pairs(fa: &VersionFeatures, a: &Unit, fb: &VersionFeatures, b: &Unit, shift: i32) -> Vec<(usize, usize)> {
    if a.n == b.n {
        return (0..a.n).map(|k| (a.first + k, b.first + k)).collect();
    }
    if b.n == 2 * a.n {
        return (0..a.n).map(|k| (a.first + k, b.first + 2 * k)).collect();
    }
    if a.n == 2 * b.n {
        return (0..b.n).map(|k| (a.first + 2 * k, b.first + k)).collect();
    }
    let one = |f: &VersionFeatures, beat: usize, sh: i32| {
        feat(f, &Unit { first: beat, n: 1, start: false, end: false, orig: vec![] }, sh).0
    };
    let ca: Vec<[f64; 12]> = (0..a.n).map(|k| one(fa, a.first + k, 0)).collect();
    let cb: Vec<[f64; 12]> = (0..b.n).map(|k| one(fb, b.first + k, shift)).collect();
    let (n, m) = (a.n, b.n);
    let mut d = vec![vec![f64::INFINITY; m + 1]; n + 1];
    d[0][0] = 0.0;
    for i in 1..=n {
        for j in 1..=m {
            let c = 1.0 - cos(&ca[i - 1], &cb[j - 1]);
            d[i][j] = c + d[i - 1][j - 1].min(d[i - 1][j]).min(d[i][j - 1]);
        }
    }
    let (mut i, mut j) = (n, m);
    let mut out = Vec::new();
    while i > 0 && j > 0 {
        out.push((a.first + i - 1, b.first + j - 1));
        let (dg, up, lf) = (d[i - 1][j - 1], d[i - 1][j], d[i][j - 1]);
        if dg <= up && dg <= lf {
            i -= 1;
            j -= 1;
        } else if up <= lf {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    out.reverse();
    out
}

/// Aligns version B to A (sec 4). `fa` and `fb` are the per-beat features over each side's
/// beats. A weak alignment is still returned, with `ALN_WEAK`; only a pair too long for
/// `MAX_ALIGN_CELLS` at 1:1 is refused, with `ALN_TOO_LONG`.
pub fn align_version(a: &Side, fa: &VersionFeatures, b: &Side, fb: &VersionFeatures) -> Outcome<Alignment> {
    align_version_within(a, fa, b, fb, MAX_ALIGN_CELLS)
}

/// `align_version` with a cell budget of `max_cells` in place of `MAX_ALIGN_CELLS`.
pub fn align_version_within(
    a: &Side,
    fa: &VersionFeatures,
    b: &Side,
    fb: &VersionFeatures,
    max_cells: usize,
) -> Outcome<Alignment> {
    let mut diags: Diagnostics = Vec::new();
    // Checked before any matrix is built: two 3-hour recordings would need gigabytes
    // (SPEC-NOTES 92a). Overflowing counts are over the budget too.
    let cells = |n: usize, m: usize| (n + 1).saturating_mul(m + 1);
    // every transposition, the global-chroma estimate first, so ties keep it (SPEC-NOTES: the
    // global estimate alone misses a third of live takes)
    let k0 = oti(fa, fb);
    let shifts: Vec<i32> = std::iter::once(k0).chain((-6..6).filter(|&s| s != k0)).collect();
    let ua = units_one(a);
    let fa_u: Vec<Feat> = ua.iter().map(|u| feat(fa, u, 0)).collect();
    let mut runs: Vec<(Ratio, Vec<Unit>, Path, i32)> = Vec::new();
    let ub1 = units_one(b);
    if cells(ua.len(), ub1.len()) > max_cells {
        return Outcome::fail(vec![Diag::error(
            "ALN_TOO_LONG",
            format!(
                "These recordings are too long to line up ({} and {} bars; the limit is {} bar pairs).",
                ua.len(),
                ub1.len(),
                max_cells
            ),
        )]);
    }
    let mut candidates: Vec<(Ratio, Vec<Unit>)> =
        vec![(Ratio::One, ub1), (Ratio::Half, units_merged(b, 0)), (Ratio::Half, units_merged(b, 1))];
    // B split in half doubles its units: tried only when that still fits.
    let split = units_split(b);
    if cells(ua.len(), split.len()) <= max_cells {
        candidates.push((Ratio::Double, split));
    } else {
        diags.push(Diag::info(
            "ALN_RATIO_SKIPPED",
            "These recordings are too long to also try the second at half the first's beat rate, so that ratio was not compared.",
        ));
    }
    for (r, ub) in candidates {
        for &k in &shifts {
            let fb_u: Vec<Feat> = ub.iter().map(|u| feat(fb, u, k)).collect();
            let c: Vec<Vec<f32>> = fa_u.iter().map(|x| fb_u.iter().map(|y| cost(x, y)).collect()).collect();
            let p = gotoh(&ua, &ub, &c);
            // per ratio, the best phase and transposition only
            if let Some(prev) = runs.iter_mut().find(|x| x.0 == r) {
                if p.objective < prev.2.objective {
                    *prev = (r, ub.clone(), p, k);
                }
            } else {
                runs.push((r, ub.clone(), p, k));
            }
        }
    }
    // normalized objective (lower is better): per A bar
    let norm = |p: &Path| p.objective as f64 / ua.len().max(1) as f64;
    let mut best = 0usize;
    for i in 1..runs.len() {
        if norm(&runs[i].2) < norm(&runs[best].2) {
            best = i;
        }
    }
    let tol = |x: f64| RATIO_PREFER * x.abs().max(1e-9);
    let b0 = norm(&runs[best].2);
    if best != 0 && norm(&runs[0].2) <= b0 + tol(b0) {
        best = 0;
    }
    let close: Vec<&str> =
        (0..runs.len()).filter(|&i| i != best && norm(&runs[i].2) <= b0 + tol(b0)).map(|i| runs[i].0.name()).collect();
    if !close.is_empty() {
        diags.push(Diag::info(
            "ALN_RATIO_AMBIGUOUS",
            format!("The {} beat ratio fits almost as well as {}.", close.join(" and "), runs[best].0.name()),
        ));
    }
    let (ratio, ub, path, k) = runs.swap_remove(best);

    // bar pairs in B's own bar numbers, beat anchors, coverage
    let mut bar_pairs: Vec<(i64, i64)> = Vec::new();
    let mut anchors: Vec<(i64, i64)> = Vec::new();
    let mut seen_b = vec![false; b.bars.len()];
    let mut matched_a = 0usize;
    for &(x, y) in &path.pairs {
        match (x, y) {
            (Some(i), Some(j)) => {
                matched_a += 1;
                for &o in &ub[j].orig {
                    seen_b[o] = true;
                    bar_pairs.push((i as i64, o as i64));
                }
                for (ia, ib) in beat_pairs(fa, &ua[i], fb, &ub[j], k) {
                    if ia < a.beats.len() && ib < b.beats.len() {
                        anchors.push((a.beats[ia], b.beats[ib]));
                    }
                }
            }
            (Some(i), None) => bar_pairs.push((i as i64, -1)),
            (None, Some(j)) => {
                for &o in &ub[j].orig {
                    bar_pairs.push((-1, o as i64));
                }
            }
            (None, None) => {}
        }
    }
    bar_pairs.dedup();
    let time_map = monotone(anchors);
    let score = if path.matched > 0 { permille(1.0 - path.matched_cost as f64 / path.matched as f64) } else { 0 };
    let coverage_a = permille(matched_a as f64 / ua.len().max(1) as f64);
    let coverage_b = permille(seen_b.iter().filter(|&&s| s).count() as f64 / seen_b.len().max(1) as f64);

    // label map: the majority B label of each A label (sec 4.5)
    let mut b_order: Vec<&str> = Vec::new();
    for l in &b.labels {
        if !b_order.contains(&l.as_str()) {
            b_order.push(l);
        }
    }
    let mut a_order: Vec<&str> = Vec::new();
    for l in &a.labels {
        if !a_order.contains(&l.as_str()) {
            a_order.push(l);
        }
    }
    let mut label_map = Vec::new();
    for la in &a_order {
        let mut votes = vec![0usize; b_order.len()];
        for &(x, y) in &bar_pairs {
            if x >= 0 && y >= 0 && a.labels[x as usize] == *la {
                if let Some(p) = b_order.iter().position(|l| *l == b.labels[y as usize]) {
                    votes[p] += 1;
                }
            }
        }
        let mut bi: Option<usize> = None;
        for (p, &v) in votes.iter().enumerate() {
            if v > 0 && bi.is_none_or(|q| v > votes[q]) {
                bi = Some(p);
            }
        }
        label_map.push((la.to_string(), bi.map(|p| b_order[p].to_string())));
    }
    if !label_map.is_empty() {
        let s: Vec<String> = label_map.iter().map(|(x, y)| format!("{x}→{}", y.as_deref().unwrap_or("none"))).collect();
        diags.push(Diag::info("ALN_LABEL_MAP", format!("Sections map as {}.", s.join(", "))));
    }
    // also weak when the alignment gains nothing over leaving every bar unmatched (SPEC-NOTES:
    // matches are only taken where they pay, so an unrelated pair can clear both gates)
    let gain = path.objective / ua.len().max(1) as f32;
    if score < WEAK_SCORE || coverage_a < WEAK_COVERAGE || gain >= 0.0 {
        diags.push(Diag::warning(
            "ALN_WEAK",
            format!(
                "The versions line up weakly (score {}‰, {}‰ of bars matched), so the mapping may be wrong.",
                score, coverage_a
            ),
        ));
    }
    Outcome::ok(
        Alignment {
            kind: "version",
            transposition: k,
            ratio,
            bar_pairs,
            time_map,
            score,
            coverage_a,
            coverage_b,
            label_map,
        },
        diags,
    )
}
