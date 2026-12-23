//! Version features and version identification (07 sec 8): beat-synchronous chroma, timbre
//! and energy; the optimal transposition index; a bar-level cross-recurrence scored by
//! Smith–Waterman.

use mpe_beat::frontend::{Features, N_MELS};
use mpe_beat::meter::spans;
use mpe_core::dmath;

/// Decision threshold on the normalized score (07 sec 8.3).
pub const VERSION_THRESHOLD: f64 = 0.65;
pub const N_MFCC: usize = 12;
/// Smith–Waterman scores (07 sec 8.3).
const SW_MATCH: f64 = 1.0;
const SW_MISMATCH: f64 = -0.9;
const SW_GAP_OPEN: f64 = -0.7;
const SW_GAP_EXTEND: f64 = -0.3;
/// Share of the other song's bars that count as nearest neighbours.
pub const NN_SHARE: f64 = 0.10;
/// Largest distance a cross-recurrence cell may have (SPEC-NOTES); the default leaves the gate
/// open, since it only helped with ground-truth downbeats.
pub const D_MAX: f64 = 9.0;
/// Weight of the timbre distance next to the chroma distance (SPEC-NOTES).
pub const W_TIMBRE: f64 = 0.15;
/// Weight of the rhythm distance (SPEC-NOTES).
pub const W_RHYTHM: f64 = 0.25;
/// Onset-pattern positions per beat, and beats of a bar that the bar's pattern keeps.
pub const N_RHYTHM: usize = 4;
const RHYTHM_BEATS: usize = 4;
/// Steps (beats, or bars at bar level) of context in each vector (delay embedding, SPEC-NOTES).
pub const EMBED: usize = 8;
/// Transposition candidates tried, best global-chroma fits first (SPEC-NOTES).
pub const OTI_TRIES: usize = 2;

/// Per-beat features (07 sec 8.1) and the bars that group them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VersionFeatures {
    pub chroma: Vec<[u8; 12]>,
    pub timbre: Vec<[i8; N_MFCC]>,
    pub energy: Vec<u8>,
    /// Onset pattern: the peak onset strength in each quarter of the beat, scaled to the
    /// beat's own peak (SPEC-NOTES: an addition to 07 sec 8.1).
    pub rhythm: Vec<[u8; N_RHYTHM]>,
    /// `(first_beat, beats)` for every bar that starts at a downbeat.
    pub bars: Vec<(usize, usize)>,
}

fn dct_row(m: usize) -> Vec<f64> {
    (0..N_MELS)
        .map(|k| dmath::cos(core::f64::consts::PI * m as f64 * (2 * k + 1) as f64 / (2.0 * N_MELS as f64)))
        .collect()
}

/// Features for a song from its front-end features, PCM, beats (samples) and downbeats
/// (indexes into `beats`, as in the beats artifact).
pub fn features(f: &Features, pcm: &[f32], beats: &[i64], downbeats: &[i64]) -> VersionFeatures {
    let nf = f.n_frames;
    let sp = spans(beats, nf);
    let nb = beats.len();
    let table: Vec<Vec<f64>> = (1..=N_MFCC).map(dct_row).collect();
    let mut chroma = Vec::with_capacity(nb);
    let mut mfcc = vec![[0.0f64; N_MFCC]; nb];
    let mut rms_db = Vec::with_capacity(nb);
    let mut rhythm = Vec::with_capacity(nb);
    for (i, &(a, b)) in sp.iter().enumerate() {
        let mut r = [0.0f32; N_RHYTHM];
        let w = (b - a) as f64;
        for n in a..b.min(f.onset.len()) {
            let q = (((n - a) as f64 / w * N_RHYTHM as f64) as usize).min(N_RHYTHM - 1);
            r[q] = r[q].max(f.onset[n]);
        }
        let peak = r.iter().fold(0.0f32, |m, v| m.max(*v));
        let mut rq = [0u8; N_RHYTHM];
        if peak > 0.0 {
            for q in 0..N_RHYTHM {
                rq[q] = dmath::round_half_even(r[q] as f64 / peak as f64 * 255.0) as u8;
            }
        }
        rhythm.push(rq);
        let (a, b) = (a.min(f.chroma.len()), b.min(f.chroma.len()));
        let cnt = (b - a).max(1) as f64;
        let mut c = [0.0f64; 12];
        let mut mel = [0.0f64; N_MELS];
        for n in a..b {
            for (j, v) in f.chroma[n].iter().enumerate() {
                c[j] += *v as f64;
            }
            for (j, v) in f.logmel[n * N_MELS..(n + 1) * N_MELS].iter().enumerate() {
                mel[j] += *v as f64;
            }
        }
        let mut s = 0.0;
        for v in &c {
            s += v * v;
        }
        let norm = dmath::sqrt(s);
        let mut q = [0u8; 12];
        for j in 0..12 {
            q[j] = if norm > 0.0 { dmath::round_half_even(c[j] / norm * 255.0).clamp(0.0, 255.0) as u8 } else { 0 };
        }
        chroma.push(q);
        for (m, row) in table.iter().enumerate() {
            let mut s = 0.0;
            for (j, &l) in mel.iter().enumerate() {
                s += l / cnt * row[j];
            }
            mfcc[i][m] = s;
        }
        // beat RMS over the beat's samples
        let sa = (beats[i].max(0) as usize).min(pcm.len());
        let sb = if i + 1 < nb { beats[i + 1].max(0) as usize } else { sa + (b - a) * mpe_core::HOP as usize }
            .min(pcm.len());
        let mut e = 0.0f64;
        for v in &pcm[sa..sb.max(sa)] {
            e += (*v as f64) * (*v as f64);
        }
        let ms = e / (sb.saturating_sub(sa)).max(1) as f64;
        rms_db.push(10.0 * dmath::log10(ms + 1e-12));
    }
    // timbre: z-score over the song
    let mut timbre = vec![[0i8; N_MFCC]; nb];
    for m in 0..N_MFCC {
        let mut mean = 0.0;
        for v in &mfcc {
            mean += v[m];
        }
        mean /= nb.max(1) as f64;
        let mut var = 0.0;
        for v in &mfcc {
            var += (v[m] - mean) * (v[m] - mean);
        }
        let sd = dmath::sqrt(var / nb.max(1) as f64);
        for (i, v) in mfcc.iter().enumerate() {
            let z = if sd > 0.0 { (v[m] - mean) / sd } else { 0.0 };
            timbre[i][m] = dmath::round_half_even(z * 32.0).clamp(-127.0, 127.0) as i8;
        }
    }
    // energy: rank percentile (ties by beat index)
    let mut order: Vec<usize> = (0..nb).collect();
    order.sort_by(|&x, &y| rms_db[x].total_cmp(&rms_db[y]).then(x.cmp(&y)));
    let mut energy = vec![0u8; nb];
    for (rank, &i) in order.iter().enumerate() {
        energy[i] = if nb > 1 { dmath::round_half_even(rank as f64 * 255.0 / (nb - 1) as f64) as u8 } else { 255 };
    }
    // bars: beats from each downbeat to the next
    let mut starts: Vec<usize> =
        downbeats.iter().filter(|&&d| d >= 0 && (d as usize) < nb).map(|&d| d as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut bars = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let e = starts.get(k + 1).copied().unwrap_or(nb);
        if e > s {
            bars.push((s, e - s));
        }
    }
    VersionFeatures { chroma, timbre, energy, rhythm, bars }
}

/// Global chroma of a song: integer sums of the quantized beat chroma.
fn global(x: &VersionFeatures) -> [u64; 12] {
    let mut g = [0u64; 12];
    for c in &x.chroma {
        for j in 0..12 {
            g[j] += c[j] as u64;
        }
    }
    g
}

/// Transpositions ranked by global-chroma fit, best first (ties to the smaller `k`).
fn oti_ranked(x: &VersionFeatures, y: &VersionFeatures) -> Vec<i32> {
    let (gx, gy) = (global(x), global(y));
    let mut s: Vec<(u128, usize)> = (0..12)
        .map(|k| {
            let mut v = 0u128;
            for i in 0..12 {
                v += gx[i] as u128 * gy[(i + k) % 12] as u128;
            }
            (v, k)
        })
        .collect();
    s.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    s.into_iter().map(|(_, k)| if k > 5 { k as i32 - 12 } else { k as i32 }).collect()
}

/// Optimal transposition index (07 sec 8.2): the semitones `y` sits above `x`, in −6..=5.
/// Integer arithmetic, so ties are exact and go to the smallest `k`.
pub fn oti(x: &VersionFeatures, y: &VersionFeatures) -> i32 {
    oti_ranked(x, y)[0]
}

type BarVec = ([f64; 12], [f64; N_MFCC], [f64; N_RHYTHM * RHYTHM_BEATS]);

/// Unit sequences (bars, or single beats): mean beat chroma (read `shift` semitones up,
/// mean-free, L2), mean timbre and the onset pattern.
fn bar_seq(x: &VersionFeatures, shift: i32, beat_level: bool) -> Vec<BarVec> {
    let k = shift.rem_euclid(12) as usize;
    let units: Vec<(usize, usize)> =
        if beat_level { (0..x.chroma.len()).map(|b| (b, 1)).collect() } else { x.bars.clone() };
    units
        .iter()
        .map(|&(s, n)| {
            let mut c = [0.0f64; 12];
            let mut t = [0.0f64; N_MFCC];
            for b in s..(s + n).min(x.chroma.len()) {
                for (i, ci) in c.iter_mut().enumerate() {
                    *ci += x.chroma[b][(i + k) % 12] as f64;
                }
                for (tm, &v) in t.iter_mut().zip(&x.timbre[b]) {
                    *tm += v as f64 / 32.0;
                }
            }
            let mut mean = 0.0;
            for v in &c {
                mean += v / 12.0;
            }
            let mut s2 = 0.0;
            for v in c.iter_mut() {
                *v -= mean;
                s2 += *v * *v;
            }
            let nrm = dmath::sqrt(s2);
            if nrm > 0.0 {
                for v in c.iter_mut() {
                    *v /= nrm;
                }
            }
            for v in t.iter_mut() {
                *v /= n.max(1) as f64;
            }
            let mut r = [0.0f64; N_RHYTHM * RHYTHM_BEATS];
            for (bi, b) in (s..(s + n).min(x.rhythm.len())).take(RHYTHM_BEATS).enumerate() {
                for q in 0..N_RHYTHM {
                    r[bi * N_RHYTHM + q] = x.rhythm[b][q] as f64;
                }
            }
            let mut mean = 0.0;
            for v in &r {
                mean += v / r.len() as f64;
            }
            let mut s2 = 0.0;
            for v in r.iter_mut() {
                *v -= mean;
                s2 += *v * *v;
            }
            let nrm = dmath::sqrt(s2);
            if nrm > 0.0 {
                for v in r.iter_mut() {
                    *v /= nrm;
                }
            }
            (c, t, r)
        })
        .collect()
}

fn dist1(a: &BarVec, b: &BarVec, p: &VersionParams) -> f64 {
    let mut dot = 0.0;
    for i in 0..12 {
        dot += a.0[i] * b.0[i];
    }
    let mut dt = 0.0;
    for m in 0..N_MFCC {
        let d = a.1[m] - b.1[m];
        dt += d * d;
    }
    let mut dr = 0.0;
    for (p, q) in a.2.iter().zip(b.2.iter()) {
        dr += p * q;
    }
    (1.0 - dot) + p.w_timbre * dmath::sqrt(dt / N_MFCC as f64) + p.w_rhythm * (1.0 - dr)
}

/// Indices of the `k` smallest values (ties by index).
fn nearest(d: &[f64], k: usize) -> Vec<usize> {
    let mut o: Vec<usize> = (0..d.len()).collect();
    o.sort_by(|&a, &b| d[a].total_cmp(&d[b]).then(a.cmp(&b)));
    o.truncate(k);
    o
}

/// The version score (07 sec 8.3) of two songs, and the OTI used.
#[derive(Clone, Debug, PartialEq)]
pub struct VersionScore {
    pub score: f64,
    pub oti: i32,
    pub is_version: bool,
}

/// Settings of the version score; `DEFAULT` holds the tuned values (SPEC-NOTES).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VersionParams {
    pub nn_share: f64,
    pub w_timbre: f64,
    pub w_rhythm: f64,
    pub embed: usize,
    /// A cross-recurrence cell also needs its distance at or below this.
    pub d_max: f64,
    pub oti_tries: usize,
    pub threshold: f64,
    /// Sequences of beats rather than bars (SPEC-NOTES).
    pub beat_level: bool,
}

pub const DEFAULT: VersionParams = VersionParams {
    nn_share: NN_SHARE,
    w_timbre: W_TIMBRE,
    w_rhythm: W_RHYTHM,
    embed: EMBED,
    d_max: D_MAX,
    oti_tries: OTI_TRIES,
    threshold: VERSION_THRESHOLD,
    beat_level: true,
};

/// The score at the best of the first `OTI_TRIES` transpositions (the first wins ties).
pub fn version_score(x: &VersionFeatures, y: &VersionFeatures) -> VersionScore {
    version_score_with(x, y, &DEFAULT)
}

pub fn version_score_with(x: &VersionFeatures, y: &VersionFeatures, p: &VersionParams) -> VersionScore {
    let bx = bar_seq(x, 0, p.beat_level);
    let mut best: Option<(f64, i32)> = None;
    for &t in oti_ranked(x, y).iter().take(p.oti_tries) {
        let s = score_at(&bx, &bar_seq(y, t, p.beat_level), p);
        if best.is_none_or(|b| s > b.0) {
            best = Some((s, t));
        }
    }
    let (score, t) = best.unwrap();
    VersionScore { score, oti: t, is_version: score >= p.threshold }
}

fn score_at(bx: &[BarVec], by: &[BarVec], p: &VersionParams) -> f64 {
    let (n, m) = (bx.len(), by.len());
    if n == 0 || m == 0 {
        return 0.0;
    }
    let mut d1 = vec![0.0f64; n * m];
    for i in 0..n {
        for j in 0..m {
            d1[i * m + j] = dist1(&bx[i], &by[j], p);
        }
    }
    // delay embedding: the mean over up to `embed` units along the diagonal
    let mut d = vec![0.0f64; n * m];
    for i in 0..n {
        for j in 0..m {
            let k = p.embed.min(n - i).min(m - j).max(1);
            let mut s = 0.0;
            for e in 0..k {
                s += d1[(i + e) * m + j + e];
            }
            d[i * m + j] = s / k as f64;
        }
    }
    let kx = ((p.nn_share * m as f64).ceil() as usize).max(1);
    let ky = ((p.nn_share * n as f64).ceil() as usize).max(1);
    let mut near_y = vec![vec![false; m]; n];
    for i in 0..n {
        for j in nearest(&d[i * m..(i + 1) * m], kx) {
            near_y[i][j] = true;
        }
    }
    let mut c = vec![vec![false; m]; n];
    for j in 0..m {
        let col: Vec<f64> = (0..n).map(|i| d[i * m + j]).collect();
        for i in nearest(&col, ky) {
            c[i][j] = near_y[i][j] && d[i * m + j] <= p.d_max;
        }
    }
    smith_waterman(&c) / n.min(m) as f64
}

/// Local alignment over a binary cross-recurrence with affine gaps (Gotoh).
fn smith_waterman(c: &[Vec<bool>]) -> f64 {
    let n = c.len();
    let m = c.first().map(|r| r.len()).unwrap_or(0);
    let neg = f64::NEG_INFINITY;
    let mut h = vec![vec![0.0f64; m + 1]; n + 1];
    let mut e = vec![vec![neg; m + 1]; n + 1];
    let mut f = vec![vec![neg; m + 1]; n + 1];
    let mut best = 0.0f64;
    for i in 1..=n {
        for j in 1..=m {
            e[i][j] = (h[i][j - 1] + SW_GAP_OPEN).max(e[i][j - 1] + SW_GAP_EXTEND);
            f[i][j] = (h[i - 1][j] + SW_GAP_OPEN).max(f[i - 1][j] + SW_GAP_EXTEND);
            let diag = h[i - 1][j - 1] + if c[i - 1][j - 1] { SW_MATCH } else { SW_MISMATCH };
            let v = diag.max(e[i][j]).max(f[i][j]).max(0.0);
            h[i][j] = v;
            best = best.max(v);
        }
    }
    best
}

impl VersionFeatures {
    /// The `VersionFeatures` artifact (`schemas/version-features.schema.json`); the onset
    /// pattern and the bars are extra fields.
    pub fn to_artifact(&self, beats_id: &str, tuning_cents: i64) -> serde_json::Value {
        use base64::Engine;
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let chroma: Vec<u8> = self.chroma.iter().flatten().copied().collect();
        let timbre: Vec<u8> = self.timbre.iter().flatten().map(|&v| v as u8).collect();
        let rhythm: Vec<u8> = self.rhythm.iter().flatten().copied().collect();
        let g = global(self);
        let peak = g.iter().copied().max().unwrap_or(0).max(1);
        let key: Vec<u64> = g.iter().map(|&v| (v as u128 * 65_535 / peak as u128) as u64).collect();
        let mut v = serde_json::json!({
            "schema": "mpe.version-features/1", "beats_id": beats_id, "beats": self.chroma.len(),
            "chroma": b64(&chroma), "timbre": b64(&timbre), "energy": b64(&self.energy),
            "tuning_cents": tuning_cents.clamp(-50, 50), "key_profile": key,
            "rhythm": b64(&rhythm),
            "bars": self.bars.iter().map(|&(s, n)| [s, n]).collect::<Vec<_>>(),
        });
        if let Ok(id) = mpe_core::content_id(&v) {
            v["id"] = serde_json::json!(id);
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sw_counts_a_diagonal_and_bridges_a_gap() {
        let mut c = vec![vec![false; 10]; 10];
        for (i, row) in c.iter_mut().enumerate() {
            row[i] = true;
        }
        assert_eq!(smith_waterman(&c), 10.0);
        // a two-bar insertion in y: 5 + gap (open + extend) + 5
        let mut c = vec![vec![false; 12]; 10];
        for (i, row) in c.iter_mut().enumerate() {
            row[if i < 5 { i } else { i + 2 }] = true;
        }
        assert!((smith_waterman(&c) - (10.0 - 0.7 - 0.3)).abs() < 1e-9);
    }

    #[test]
    fn oti_finds_a_rotation() {
        let x =
            VersionFeatures { chroma: vec![[200, 0, 90, 0, 150, 30, 0, 180, 0, 60, 0, 40]; 4], ..Default::default() };
        let mut y = x.clone();
        for c in y.chroma.iter_mut() {
            c.rotate_right(2); // y is x two semitones up
        }
        assert_eq!(oti(&x, &y), 2);
        assert_eq!(oti(&y, &x), -2);
        assert_eq!(oti(&x, &x), 0);
    }
}
