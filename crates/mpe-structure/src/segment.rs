//! Phrases, sections and labels (06 sec 4–5).

use crate::features::DIM;
use crate::ssm::{cos_shift, norm, Mat};

/// Phrase length penalty `π(ℓ)`.
pub fn pi(l: usize) -> f64 {
    match l {
        4 | 8 => 0.0,
        2 => 0.6,
        16 => 0.4,
        6 => 0.5,
        _ => 1.0 + 0.1 * (l as f64 - 4.0).abs(),
    }
}

pub const MAX_PHRASE: usize = 16;

/// Phrase DP over bars: `Φ(k) = min_ℓ Φ(k−ℓ) − E(k−ℓ) + π(ℓ)`, ties to the longer `ℓ`.
/// Returns `(start_bar, bars)`.
pub fn phrase_dp(e: &[f64]) -> Vec<(usize, usize)> {
    let k = e.len();
    if k == 0 {
        return vec![];
    }
    let mut phi = vec![f64::INFINITY; k + 1];
    let mut back = vec![0usize; k + 1];
    phi[0] = 0.0;
    for j in 1..=k {
        for l in (1..=MAX_PHRASE.min(j)).rev() {
            let c = phi[j - l] - e[j - l] + pi(l);
            if c < phi[j] {
                phi[j] = c;
                back[j] = l;
            }
        }
    }
    let mut out = Vec::new();
    let mut j = k;
    while j > 0 {
        let l = back[j];
        out.push((j - l, l));
        j -= l;
    }
    out.reverse();
    out
}

pub const MU: f64 = 1.0;
pub const NU: f64 = 0.35;

/// 2-D prefix sums of `1 − S`, and prefix sums of its diagonal, for mean within-section
/// dissimilarity in O(1). Summing the diagonal per call made the section DP cubic in bars: about
/// 20 s for 6 000 bars, a 3-hour song (SPEC-NOTES 68b).
struct Prefix {
    n: usize,
    p: Vec<f64>,
    d: Vec<f64>,
}

impl Prefix {
    fn new(s: &Mat) -> Self {
        let n = s.n;
        let mut p = vec![0.0; (n + 1) * (n + 1)];
        for i in 0..n {
            for j in 0..n {
                p[(i + 1) * (n + 1) + j + 1] =
                    (1.0 - s.at(i, j)) + p[i * (n + 1) + j + 1] + p[(i + 1) * (n + 1) + j] - p[i * (n + 1) + j];
            }
        }
        let mut d = vec![0.0; n + 1];
        for i in 0..n {
            d[i + 1] = d[i] + (1.0 - s.at(i, i));
        }
        Prefix { n, p, d }
    }
    /// Mean of `1 − S(i, j)` over `i ≠ j` in bars `a..b`; 0 for a single bar.
    fn mean_off_diag(&self, a: usize, b: usize) -> f64 {
        let m = b - a;
        if m < 2 {
            return 0.0;
        }
        let w = self.n + 1;
        let block = self.p[b * w + b] - self.p[a * w + b] - self.p[b * w + a] + self.p[a * w + a];
        let diag = self.d[b] - self.d[a];
        (block - diag) / (m * (m - 1)) as f64
    }
}

/// Section DP over phrases. `cost(p..q) = −E(first bar of p) + μ·within(p..q) + ν`; sections
/// have at least 2 phrases except the first and last. Ties keep the longer section.
/// Returns `(start_phrase, phrases)`.
pub fn section_dp(phrases: &[(usize, usize)], e: &[f64], s: &Mat) -> Vec<(usize, usize)> {
    let m = phrases.len();
    if m == 0 {
        return vec![];
    }
    let pre = Prefix::new(s);
    let bar_end = |q: usize| if q < m { phrases[q].0 } else { s.n };
    let mut psi = vec![f64::INFINITY; m + 1];
    let mut back = vec![0usize; m + 1];
    psi[0] = 0.0;
    for q in 1..=m {
        for p in 0..q {
            if !psi[p].is_finite() {
                continue;
            }
            if q - p < 2 && p != 0 && q != m {
                continue;
            }
            let a = phrases[p].0;
            // the within term counts once per phrase, so one long section is not cheaper than
            // the sections it is made of
            let c = psi[p] - e[a] + MU * (q - p) as f64 * pre.mean_off_diag(a, bar_end(q)) + NU;
            if c < psi[q] {
                psi[q] = c;
                back[q] = p;
            }
        }
    }
    let mut out = Vec::new();
    let mut q = m;
    while q > 0 {
        let p = back[q];
        out.push((p, q - p));
        q = p;
    }
    out.reverse();
    out
}

/// Transposition-invariant segment similarity: the best diagonal path score over offsets with
/// overlap ≥ min(m, n)/2, maximized over one chroma rotation for the whole pair.
pub fn sigma(x: (usize, usize), y: (usize, usize), v: &[[f64; DIM]], norms: &[f64]) -> f64 {
    let (xa, m) = x;
    let (ya, n) = y;
    if m == 0 || n == 0 {
        return 0.0;
    }
    let min_ov = m.min(n).div_ceil(2).max(1);
    let mut best = f64::NEG_INFINITY;
    for r in 0..12 {
        // δ: y index = x index + δ
        let lo = -(m as i64) + 1;
        let hi = n as i64 - 1;
        for d in lo..=hi {
            let i0 = (-d).max(0) as usize;
            let i1 = m.min((n as i64 - d).max(0) as usize);
            if i1 <= i0 || i1 - i0 < min_ov {
                continue;
            }
            let mut t = 0.0;
            for i in i0..i1 {
                let j = (i as i64 + d) as usize;
                let (bi, bj) = (xa + i, ya + j);
                t += (cos_shift(&v[bi], norms[bi], &v[bj], norms[bj], r) + 1.0) / 2.0;
            }
            let mean = t / (i1 - i0) as f64;
            if mean > best {
                best = mean;
            }
        }
    }
    if best.is_finite() {
        best
    } else {
        0.0
    }
}

pub const THETA: f64 = 0.78;

/// Pairwise σ over sections given as bar spans.
pub fn sigma_matrix(spans: &[(usize, usize)], v: &[[f64; DIM]]) -> Vec<Vec<f64>> {
    let norms: Vec<f64> = v.iter().map(norm).collect();
    let n = spans.len();
    let mut out = vec![vec![1.0; n]; n];
    for i in 0..n {
        for j in i + 1..n {
            let s = sigma(spans[i], spans[j], v, &norms);
            out[i][j] = s;
            out[j][i] = s;
        }
    }
    out
}

/// One σ in fixed point: `2^-32` steps, so cluster sums add exactly in any order.
const SIG_ONE: f64 = 4_294_967_296.0;

/// A merge candidate: the σ sum over the pair's sections, how many section pairs that is, and
/// the two clusters by their first section (`a < b`).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Pair {
    sum: i64,
    pairs: u64,
    a: u32,
    b: u32,
}

impl Ord for Pair {
    /// Higher mean first; equal means in order of `(a, b)`, smallest first.
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        let l = self.sum as i128 * o.pairs as i128;
        let r = o.sum as i128 * self.pairs as i128;
        l.cmp(&r).then_with(|| (o.a, o.b).cmp(&(self.a, self.b)))
    }
}

impl PartialOrd for Pair {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// Average-linkage clustering with threshold θ; ties merge the pair with the smallest first
/// index. Returns a cluster id per section, numbered by first appearance.
///
/// The σ sums between clusters are kept and updated on each merge, and the candidates wait in
/// a heap, so the whole run is quadratic in sections (times a log) rather than cubic. Sums are
/// kept in fixed point so that they do not depend on the order of merges.
pub fn cluster(sig: &[Vec<f64>], theta: f64) -> Vec<usize> {
    let n = sig.len();
    let q = |x: f64| (x * SIG_ONE).round() as i64;
    // sum[a * n + b]: σ sum between the clusters whose first sections are a and b.
    let mut sum: Vec<i64> = vec![0; n * n];
    for i in 0..n {
        for j in 0..n {
            if i != j {
                sum[i * n + j] = q(sig[i][j]);
            }
        }
    }
    let mut size = vec![1u64; n];
    let mut alive = vec![true; n];
    let mut parent: Vec<usize> = (0..n).collect();
    let mut first = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            let s = sum[a * n + b];
            if s as f64 / SIG_ONE >= theta {
                first.push(Pair { sum: s, pairs: 1, a: a as u32, b: b as u32 });
            }
        }
    }
    // Every live cluster pair at or above θ has exactly one current entry in the heap; `live`
    // counts them, so the loop ends without draining the stale entries left behind.
    let mut live = first.len();
    let mut heap = std::collections::BinaryHeap::from(first);
    let at_theta = |sum: i64, pairs: u64| sum as f64 / pairs as f64 / SIG_ONE >= theta;
    while live > 0 {
        let Some(p) = heap.pop() else { break };
        let (a, b) = (p.a as usize, p.b as usize);
        // Stale: a side was merged away, or grew since this entry was pushed.
        if !alive[a] || !alive[b] || p.pairs != size[a] * size[b] {
            continue;
        }
        live -= 1;
        alive[b] = false;
        parent[b] = a;
        for c in 0..n {
            if !alive[c] || c == a {
                continue;
            }
            // The entries for (a, c) and (b, c) go stale.
            let (sa, sb) = (sum[a * n + c], sum[b * n + c]);
            live -= at_theta(sa, size[a] * size[c]) as usize + at_theta(sb, size[b] * size[c]) as usize;
            let s = sa + sb;
            sum[a * n + c] = s;
            sum[c * n + a] = s;
            let pairs = (size[a] + size[b]) * size[c];
            if at_theta(s, pairs) {
                let (lo, hi) = if a < c { (a, c) } else { (c, a) };
                heap.push(Pair { sum: s, pairs, a: lo as u32, b: hi as u32 });
                live += 1;
            }
        }
        size[a] += size[b];
    }
    // Every section's root is the first section of its cluster; number roots in order.
    let mut id = vec![usize::MAX; n];
    let mut next = 0;
    (0..n)
        .map(|i| {
            let mut r = i;
            while parent[r] != r {
                r = parent[r];
            }
            if id[r] == usize::MAX {
                id[r] = next;
                next += 1;
            }
            id[r]
        })
        .collect()
}

/// 06 sec 5.3. `labels` are cluster ids, `phrases` the phrase counts, `intensity` permille.
pub fn function_guess(labels: &[usize], phrases: &[usize], intensity: &[i64]) -> Vec<Option<&'static str>> {
    let n = labels.len();
    let mut out: Vec<Option<&'static str>> = vec![None; n];
    if n == 0 {
        return out;
    }
    let nl = labels.iter().max().map(|m| m + 1).unwrap_or(0);
    let count = |l: usize| labels.iter().filter(|&&x| x == l).count();
    let mean_int = |l: usize| {
        let v: Vec<i64> = (0..n).filter(|&i| labels[i] == l).map(|i| intensity[i]).collect();
        v.iter().sum::<i64>() as f64 / v.len().max(1) as f64
    };
    // chorus: largest count × mean intensity among labels occurring ≥ 2 times (first on ties)
    let mut chorus = None;
    let mut best = f64::NEG_INFINITY;
    for l in 0..nl {
        if count(l) >= 2 {
            let sc = count(l) as f64 * mean_int(l);
            if sc > best {
                best = sc;
                chorus = Some(l);
            }
        }
    }
    let mut sorted: Vec<i64> = intensity.to_vec();
    sorted.sort();
    let p25 = sorted[((sorted.len() - 1) as f64 * 0.25 + 0.5) as usize];
    for i in 0..n {
        if Some(labels[i]) == chorus {
            out[i] = Some("chorus");
        } else if i == 0 && phrases[0] <= 2 && count(labels[0]) == 1 && n > 1 {
            out[i] = Some("intro");
        } else if i == n - 1 && phrases[i] <= 2 && count(labels[i]) == 1 && n > 1 {
            out[i] = Some("outro");
        } else if intensity[i] < p25 && phrases[i] >= 2 {
            out[i] = Some("breakdown");
        }
    }
    // verse: the most frequent remaining label (first on ties)
    let mut verse = None;
    let mut vc = 0;
    for l in 0..nl {
        if Some(l) == chorus {
            continue;
        }
        let c = (0..n).filter(|&i| labels[i] == l && out[i].is_none()).count();
        if c > vc {
            vc = c;
            verse = Some(l);
        }
    }
    for i in 0..n {
        if out[i].is_none() && Some(labels[i]) == verse {
            out[i] = Some("verse");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mat(n: usize, seed: u64) -> Mat {
        let mut x = seed;
        let mut v = vec![0.0; n * n];
        for i in 0..n {
            for j in i..n {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let s = if i == j { 1.0 - (x >> 60) as f64 * 1e-17 } else { (x >> 11) as f64 / (1u64 << 53) as f64 };
                v[i * n + j] = s;
                v[j * n + i] = s;
            }
        }
        Mat { n, v }
    }

    #[test]
    fn mean_off_diag_matches_the_direct_sum() {
        let s = mat(37, 3);
        let pre = Prefix::new(&s);
        for a in 0..37 {
            for b in a..=37 {
                let m = b - a;
                let mut t = 0.0;
                for i in a..b {
                    for j in a..b {
                        if i != j {
                            t += 1.0 - s.at(i, j);
                        }
                    }
                }
                let want = if m < 2 { 0.0 } else { t / (m * (m - 1)) as f64 };
                assert!((pre.mean_off_diag(a, b) - want).abs() < 1e-12, "{a}..{b}");
            }
        }
    }

    #[test]
    fn section_dp_takes_each_interval_in_constant_time() {
        // 2 400 one-bar phrases: about 2.9 million intervals. Summing each interval's diagonal
        // again made this cubic, about 2.3·10^9 steps.
        let n = 2400;
        let s = mat(n, 5);
        let phrases: Vec<(usize, usize)> = (0..n).map(|p| (p, 1)).collect();
        let e = vec![0.1; n];
        let t = std::time::Instant::now();
        let secs = section_dp(&phrases, &e, &s);
        // about 0.15 s now and 1.6 s with the per-interval diagonal sum, in either profile
        assert!(t.elapsed().as_secs_f64() < 0.8, "{:?}", t.elapsed());
        assert_eq!(secs.iter().map(|x| x.1).sum::<usize>(), n);
    }
}
