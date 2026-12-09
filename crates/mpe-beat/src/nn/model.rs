//! The Beat This network (05 sec 7), ported from the official `beat_this/model/beat_tracker.py`
//! and `roformer.py` for inference: a convolutional stem, three frontend blocks (a partial
//! transformer across frequency and then across time, a strided convolution, batch norm, GELU),
//! a linear projection, a stack of RoFormer blocks and a summed beat/downbeat head.
//!
//! Arithmetic is `f32` with a fixed evaluation order: every dot product sums into 8 lanes
//! (element `i` into lane `i mod 8`) and combines the lanes pairwise, so the result is the
//! same on every target; there is no fused multiply-add and no threading. Activations use
//! `dmath`. Bitwise parity with PyTorch is not a goal (05 sec 7); identity across our targets is.

use super::weights::{Tensor, Weights};
use mpe_core::dmath;

/// The deterministic dot product.
#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut acc = [0.0f32; 8];
    let ca = a.chunks_exact(8);
    let cb = b.chunks_exact(8);
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        for j in 0..8 {
            acc[j] += x[j] * y[j];
        }
    }
    for (j, (x, y)) in ra.iter().zip(rb).enumerate() {
        acc[j] += x * y;
    }
    ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]))
}

fn sum(a: &[f32]) -> f32 {
    let mut acc = [0.0f32; 8];
    let ca = a.chunks_exact(8);
    let ra = ca.remainder();
    for x in ca {
        for j in 0..8 {
            acc[j] += x[j];
        }
    }
    for (j, x) in ra.iter().enumerate() {
        acc[j] += x;
    }
    ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]))
}

#[inline]
fn gelu(x: f32) -> f32 {
    0.5 * x * (1.0 + dmath::erff(x * core::f32::consts::FRAC_1_SQRT_2))
}

#[inline]
pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + dmath::expf(-x))
}

/// A linear layer. `y = b + Σ_i x_i · Wᵀ[i]`, summed over `i` in order (the weights are kept
/// transposed so the sum runs along output rows and vectorizes).
struct Lin {
    wt: Vec<f32>,
    b: Option<Vec<f32>>,
    out: usize,
    inp: usize,
}

impl Lin {
    fn new(w: &Weights, name: &str, bias: bool) -> Result<Lin, String> {
        let t = w.get(&format!("{name}.weight"))?;
        if t.shape.len() != 2 {
            return Err(format!("{name}.weight is not a matrix"));
        }
        let (out, inp) = (t.shape[0], t.shape[1]);
        if out.checked_mul(inp) != Some(t.data.len()) {
            return Err(format!("{name}.weight: the shape does not match its values"));
        }
        let b = if bias { Some(vec_of(w.get(&format!("{name}.bias"))?, out, name)?) } else { None };
        let mut wt = vec![0.0f32; out * inp];
        for o in 0..out {
            for i in 0..inp {
                wt[i * out + o] = t.data[o * inp + i];
            }
        }
        Ok(Lin { wt, b, out, inp })
    }
    /// `rows × inp` to `rows × out`.
    fn apply(&self, x: &[f32], rows: usize) -> Vec<f32> {
        let mut y = vec![0.0f32; rows * self.out];
        for r in 0..rows {
            let xr = &x[r * self.inp..(r + 1) * self.inp];
            let yr = &mut y[r * self.out..(r + 1) * self.out];
            for (i, &xv) in xr.iter().enumerate() {
                for (v, &wv) in yr.iter_mut().zip(&self.wt[i * self.out..(i + 1) * self.out]) {
                    *v += xv * wv;
                }
            }
            if let Some(b) = &self.b {
                for (v, &bv) in yr.iter_mut().zip(b) {
                    *v += bv;
                }
            }
        }
        y
    }
}

fn vec_of(t: &Tensor, n: usize, name: &str) -> Result<Vec<f32>, String> {
    if t.data.len() != n {
        return Err(format!("{name}: expected {n} values, found {}", t.data.len()));
    }
    Ok(t.data.clone())
}

/// `F.normalize(x, dim=-1) · √size · γ` on each row.
fn rms_norm(x: &[f32], rows: usize, gamma: &[f32]) -> Vec<f32> {
    let d = gamma.len();
    let scale = dmath::sqrtf(d as f32);
    let mut y = vec![0.0f32; rows * d];
    for r in 0..rows {
        let xr = &x[r * d..(r + 1) * d];
        let n = dmath::sqrtf(dot(xr, xr)).max(1e-12);
        for i in 0..d {
            y[r * d + i] = xr[i] / n * scale * gamma[i];
        }
    }
    y
}

/// Batch norm in inference mode, folded per channel: `x·a + b`.
struct Bn {
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Bn {
    fn new(w: &Weights, name: &str) -> Result<Bn, String> {
        let g = &w.get(&format!("{name}.weight"))?.data;
        let be = &w.get(&format!("{name}.bias"))?.data;
        let m = &w.get(&format!("{name}.running_mean"))?.data;
        let v = &w.get(&format!("{name}.running_var"))?.data;
        let n = g.len();
        if be.len() != n || m.len() != n || v.len() != n {
            return Err(format!("{name}: batch norm sizes differ"));
        }
        // A variance below 0 is no variance: its square root is NaN, which inference would
        // carry into the logits (SPEC-NOTES 100d). A NaN is refused too.
        if let Some(i) = v.iter().position(|&x| x.is_nan() || x < 0.0) {
            return Err(format!("{name}.running_var[{i}] is {}, and a variance cannot be negative", v[i]));
        }
        let a: Vec<f32> = (0..n).map(|i| g[i] / dmath::sqrtf(v[i] + 1e-5)).collect();
        let b: Vec<f32> = (0..n).map(|i| be[i] - m[i] * a[i]).collect();
        // finite inputs can still fold to an infinity (a huge weight over a tiny variance)
        if let Some(i) = (0..n).find(|&i| !a[i].is_finite() || !b[i].is_finite()) {
            return Err(format!("{name}: channel {i} folds to a value that is not a finite number"));
        }
        Ok(Bn { a, b })
    }
}

/// Rotary position embedding as `rotary_embedding_torch` applies it: pairs `(2i, 2i+1)`
/// rotated by `pos · freq_i`.
struct Rope {
    freqs: Vec<f32>,
}

impl Rope {
    fn apply(&self, x: &mut [f32], rows: usize, d: usize, table: &RopeTable) {
        let half = d / 2;
        for r in 0..rows {
            let row = &mut x[r * d..(r + 1) * d];
            let (c, s) = (&table.cos[r * half..(r + 1) * half], &table.sin[r * half..(r + 1) * half]);
            for i in 0..half {
                let (x0, x1) = (row[2 * i], row[2 * i + 1]);
                row[2 * i] = x0 * c[i] - x1 * s[i];
                row[2 * i + 1] = x1 * c[i] + x0 * s[i];
            }
        }
    }
    fn table(&self, n: usize) -> RopeTable {
        let half = self.freqs.len();
        let mut cos = vec![0.0f32; n * half];
        let mut sin = vec![0.0f32; n * half];
        for p in 0..n {
            for i in 0..half {
                let a = p as f32 * self.freqs[i];
                cos[p * half + i] = dmath::cosf(a);
                sin[p * half + i] = dmath::sinf(a);
            }
        }
        RopeTable { cos, sin }
    }
}

struct RopeTable {
    cos: Vec<f32>,
    sin: Vec<f32>,
}

struct Attn {
    norm: Vec<f32>,
    qkv: Lin,
    gates: Lin,
    out: Lin,
    heads: usize,
    dh: usize,
}

impl Attn {
    fn new(w: &Weights, name: &str) -> Result<Attn, String> {
        let norm = w.get(&format!("{name}.norm.gamma"))?.data.clone();
        let qkv = Lin::new(w, &format!("{name}.to_qkv"), false)?;
        let gates = Lin::new(w, &format!("{name}.to_gates"), true)?;
        let out = Lin::new(w, &format!("{name}.to_out.0"), false)?;
        let heads = gates.out;
        let dh = qkv.out / 3 / heads.max(1);
        // dh 0 would scale scores by 1/√0
        // every projection reads the normed input and the output goes back onto it
        if heads == 0
            || dh == 0
            || dh * heads * 3 != qkv.out
            || qkv.inp != norm.len()
            || gates.inp != norm.len()
            || out.inp != heads * dh
            || out.out != norm.len()
            || dh % 2 != 0
        {
            return Err(format!("{name}: attention shapes do not fit together"));
        }
        Ok(Attn { norm, qkv, gates, out, heads, dh })
    }

    /// The attention branch (without the residual) for one sequence `n × dim`.
    fn apply(&self, x: &[f32], n: usize, rope: &Rope, table: &RopeTable) -> Vec<f32> {
        let xn = rms_norm(x, n, &self.norm);
        let qkv = self.qkv.apply(&xn, n);
        let gates = self.gates.apply(&xn, n);
        let (h, d) = (self.heads, self.dh);
        let inner = h * d;
        let scale = 1.0 / dmath::sqrtf(d as f32);
        let mut cat = vec![0.0f32; n * inner];
        let mut q = vec![0.0f32; n * d];
        let mut k = vec![0.0f32; n * d];
        let mut kt = vec![0.0f32; d * n];
        let mut v = vec![0.0f32; n * d];
        let mut sc = vec![0.0f32; n];
        for hh in 0..h {
            for i in 0..n {
                let row = &qkv[i * 3 * inner..(i + 1) * 3 * inner];
                q[i * d..(i + 1) * d].copy_from_slice(&row[hh * d..(hh + 1) * d]);
                k[i * d..(i + 1) * d].copy_from_slice(&row[inner + hh * d..inner + (hh + 1) * d]);
                v[i * d..(i + 1) * d].copy_from_slice(&row[2 * inner + hh * d..2 * inner + (hh + 1) * d]);
            }
            rope.apply(&mut q, n, d, table);
            rope.apply(&mut k, n, d, table);
            for i in 0..n {
                for j in 0..d {
                    kt[j * n + i] = k[i * d + j];
                }
            }
            // Scores by rows of kᵀ and outputs by rows of v: every sum runs over its index in
            // order, and the inner loops run along contiguous rows (they vectorize).
            for i in 0..n {
                let qi = &q[i * d..(i + 1) * d];
                sc.fill(0.0);
                for (dd, &qv) in qi.iter().enumerate() {
                    for (x, &kv) in sc.iter_mut().zip(&kt[dd * n..(dd + 1) * n]) {
                        *x += qv * kv;
                    }
                }
                let mut mx = [f32::NEG_INFINITY; 8];
                for ch in sc.chunks_mut(8) {
                    for (j, x) in ch.iter_mut().enumerate() {
                        *x *= scale;
                        mx[j] = if *x > mx[j] { *x } else { mx[j] };
                    }
                }
                let m = mx.iter().fold(f32::NEG_INFINITY, |a, &b| if b > a { b } else { a });
                for x in sc.iter_mut() {
                    *x -= m;
                }
                dmath::exp_slice_f32(&mut sc);
                let z = sum(&sc);
                let o = &mut cat[i * inner + hh * d..i * inner + (hh + 1) * d];
                for (j, &p) in sc.iter().enumerate() {
                    for (ov, &vv) in o.iter_mut().zip(&v[j * d..(j + 1) * d]) {
                        *ov += p * vv;
                    }
                }
                let g = sigmoid(gates[i * h + hh]) / z;
                for ov in o.iter_mut() {
                    *ov *= g;
                }
            }
        }
        self.out.apply(&cat, n)
    }
}

struct Ff {
    norm: Vec<f32>,
    l1: Lin,
    l2: Lin,
}

impl Ff {
    fn new(w: &Weights, name: &str) -> Result<Ff, String> {
        let f = Ff {
            norm: w.get(&format!("{name}.net.0.gamma"))?.data.clone(),
            l1: Lin::new(w, &format!("{name}.net.1"), true)?,
            l2: Lin::new(w, &format!("{name}.net.4"), true)?,
        };
        let d = f.norm.len();
        if f.l1.inp != d || f.l2.inp != f.l1.out || f.l2.out != d {
            return Err(format!("{name}: feed-forward shapes do not fit together"));
        }
        Ok(f)
    }
    fn apply(&self, x: &[f32], n: usize) -> Vec<f32> {
        let xn = rms_norm(x, n, &self.norm);
        let mut h = self.l1.apply(&xn, n);
        for v in h.iter_mut() {
            *v = gelu(*v);
        }
        self.l2.apply(&h, n)
    }
}

/// `x += attn(x); x += ff(x)` on one sequence.
fn block(x: &mut [f32], n: usize, a: &Attn, f: &Ff, rope: &Rope, table: &RopeTable) {
    let y = a.apply(x, n, rope, table);
    for (v, d) in x.iter_mut().zip(&y) {
        *v += d;
    }
    let y = f.apply(x, n);
    for (v, d) in x.iter_mut().zip(&y) {
        *v += d;
    }
}

/// Conv2d with kernel `(kh, 3)`, stride `(kh, 1)`, padding `(0, 1)` and no bias on a
/// `(C, F, T)` tensor, followed by batch norm and GELU.
struct ConvBlock {
    w: Vec<f32>,
    out: usize,
    inp: usize,
    kh: usize,
    bn: Bn,
}

impl ConvBlock {
    fn new(w: &Weights, conv: &str, bn: &str) -> Result<ConvBlock, String> {
        let t = w.get(&format!("{conv}.weight"))?;
        // a zero size would divide by the kernel height (the stride) or index channels that
        // the previous layer never made
        if t.shape.len() != 4 || t.shape[3] != 3 || t.shape.contains(&0) {
            return Err(format!("{conv}: unexpected kernel shape {:?}", t.shape));
        }
        if t.shape.iter().try_fold(1usize, |n, &d| n.checked_mul(d)) != Some(t.data.len()) {
            return Err(format!("{conv}: the kernel shape does not match its values"));
        }
        let bn = Bn::new(w, bn)?;
        if bn.a.len() != t.shape[0] {
            return Err(format!("{conv}: batch norm size differs from the channel count"));
        }
        Ok(ConvBlock { w: t.data.clone(), out: t.shape[0], inp: t.shape[1], kh: t.shape[2], bn })
    }

    /// The output height for an input `f` bands high (stride = kernel height, no padding).
    fn height(&self, f: usize) -> usize {
        if f >= self.kh {
            (f - self.kh) / self.kh + 1
        } else {
            0
        }
    }

    fn apply(&self, x: &[f32], f: usize, t: usize) -> (Vec<f32>, usize) {
        let kh = self.kh;
        let fo = self.height(f);
        let kl = self.inp * kh * 3;
        let mut y = vec![0.0f32; self.out * fo * t];
        let mut col = vec![0.0f32; kl];
        for ff in 0..fo {
            for tt in 0..t {
                for i in 0..self.inp {
                    for kf in 0..kh {
                        let src = &x[(i * f + ff * kh + kf) * t..(i * f + ff * kh + kf + 1) * t];
                        let base = (i * kh + kf) * 3;
                        col[base] = if tt > 0 { src[tt - 1] } else { 0.0 };
                        col[base + 1] = src[tt];
                        col[base + 2] = if tt + 1 < t { src[tt + 1] } else { 0.0 };
                    }
                }
                for o in 0..self.out {
                    let v = dot(&self.w[o * kl..(o + 1) * kl], &col);
                    y[(o * fo + ff) * t + tt] = gelu(v * self.bn.a[o] + self.bn.b[o]);
                }
            }
        }
        (y, fo)
    }
}

struct Partial {
    attn_f: Attn,
    ff_f: Ff,
    attn_t: Attn,
    ff_t: Ff,
}

struct FrontBlock {
    partial: Option<Partial>,
    conv: ConvBlock,
}

pub struct BeatThis {
    bn1d: Bn,
    stem: ConvBlock,
    blocks: Vec<FrontBlock>,
    proj: Lin,
    layers: Vec<(Attn, Ff)>,
    norm: Vec<f32>,
    head: Lin,
    sum_head: bool,
    rope: Rope,
    pub weights_sha256: String,
    pub name: String,
}

impl BeatThis {
    pub fn from_weights(w: &Weights) -> Result<BeatThis, String> {
        let bn1d = Bn::new(w, "frontend.stem.bn1d")?;
        if bn1d.a.len() != super::mel::N_MELS {
            return Err("the model does not take 128 mel bands".into());
        }
        let stem = ConvBlock::new(w, "frontend.stem.conv2d", "frontend.stem.bn2d")?;
        let mut blocks = Vec::new();
        for i in 0..3 {
            let p = format!("frontend.blocks.{i}.partial");
            let partial = if w.tensors.contains_key(&format!("{p}.attnF.to_qkv.weight")) {
                Some(Partial {
                    attn_f: Attn::new(w, &format!("{p}.attnF"))?,
                    ff_f: Ff::new(w, &format!("{p}.ffF"))?,
                    attn_t: Attn::new(w, &format!("{p}.attnT"))?,
                    ff_t: Ff::new(w, &format!("{p}.ffT"))?,
                })
            } else {
                None
            };
            let conv = ConvBlock::new(w, &format!("frontend.blocks.{i}.conv2d"), &format!("frontend.blocks.{i}.norm"))?;
            blocks.push(FrontBlock { partial, conv });
        }
        let proj = Lin::new(w, "frontend.linear", true)?;
        let mut layers = Vec::new();
        while w.tensors.contains_key(&format!("transformer_blocks.layers.{}.0.to_qkv.weight", layers.len())) {
            let l = layers.len();
            layers.push((
                Attn::new(w, &format!("transformer_blocks.layers.{l}.0"))?,
                Ff::new(w, &format!("transformer_blocks.layers.{l}.1"))?,
            ));
        }
        let norm = w.get("transformer_blocks.norm.gamma")?.data.clone();
        let head = Lin::new(w, "task_heads.beat_downbeat_lin", true)?;
        if head.out != 2 || head.inp != norm.len() || proj.out != norm.len() {
            return Err("the output head does not fit the model width".into());
        }
        // Every layer must take what the one before it makes: `forward` indexes its buffers
        // by these sizes, so a file whose shapes do not chain is refused here, before any
        // audio, rather than reading past a buffer during inference.
        let mut c = 1; // the stem sees the mel spectrogram as one channel
        let mut f = super::mel::N_MELS;
        let width = |a: usize, b: usize| a.checked_mul(b).ok_or_else(|| "the model is too large".to_string());
        if stem.inp != c {
            return Err(format!("frontend.stem.conv2d takes {} input channels; the spectrogram has 1", stem.inp));
        }
        f = stem.height(f);
        c = stem.out;
        for (i, b) in blocks.iter().enumerate() {
            if let Some(p) = &b.partial {
                let dims = [
                    ("attnF", p.attn_f.norm.len()),
                    ("ffF", p.ff_f.norm.len()),
                    ("attnT", p.attn_t.norm.len()),
                    ("ffT", p.ff_t.norm.len()),
                ];
                if let Some((n, d)) = dims.iter().find(|(_, d)| *d != c) {
                    return Err(format!("frontend.blocks.{i}.partial.{n} works on {d} channels; it is given {c}"));
                }
            }
            if b.conv.inp != c {
                return Err(format!("frontend.blocks.{i}.conv2d takes {} channels; it is given {c}", b.conv.inp));
            }
            f = b.conv.height(f);
            c = b.conv.out;
        }
        if proj.inp != width(c, f)? {
            return Err(format!("frontend.linear takes {} features; the frontend gives {c}×{f}", proj.inp));
        }
        for (l, (a, fw)) in layers.iter().enumerate() {
            if a.norm.len() != proj.out || fw.norm.len() != proj.out {
                return Err(format!("transformer_blocks.layers.{l} does not fit the model width {}", proj.out));
            }
        }
        // The shared rotary embedding: its frequencies are stored with the weights when the
        // checkpoint has them; otherwise the library default (theta 10 000).
        let attns: Vec<&Attn> = blocks
            .iter()
            .filter_map(|b| b.partial.as_ref())
            .flat_map(|p| [&p.attn_f, &p.attn_t])
            .chain(layers.iter().map(|l| &l.0))
            .collect();
        let dh = attns.first().map(|a| a.dh).unwrap_or(32);
        let freqs = match w.tensors.iter().find(|(k, _)| k.ends_with("rotary_embed.freqs")) {
            Some((_, t)) => t.data.clone(),
            None => (0..dh / 2).map(|i| 1.0 / dmath::powf(10_000.0, (2 * i) as f32 / dh as f32)).collect(),
        };
        // Every attention rotates `dh / 2` pairs, one row of the shared table per position, and
        // the table's rows are `freqs.len()` long: the official model has one head size, and
        // any other length would read the wrong row (or, if shorter, past the table's end).
        if attns.iter().any(|a| freqs.len() * 2 != a.dh) {
            return Err("the rotary embedding does not match the attention head size".into());
        }
        let sum_head = w.header["hparams"]["sum_head"].as_bool().unwrap_or(true);
        Ok(BeatThis {
            bn1d,
            stem,
            blocks,
            proj,
            layers,
            norm,
            head,
            sum_head,
            rope: Rope { freqs },
            weights_sha256: w.sha256.clone(),
            name: w.name.clone(),
        })
    }

    /// Logits `(beat, downbeat)` for one chunk of log-mel frames `(t, 128)`.
    pub fn forward(&self, spect: &[f32], t: usize) -> (Vec<f32>, Vec<f32>) {
        let nm = super::mel::N_MELS;
        // stem: batch norm across mel bands, then (1, F, T)
        let mut x = vec![0.0f32; nm * t];
        for tt in 0..t {
            for f in 0..nm {
                x[f * t + tt] = spect[tt * nm + f] * self.bn1d.a[f] + self.bn1d.b[f];
            }
        }
        let (mut x, mut f) = self.stem.apply(&x, nm, t);
        let mut c = self.stem.out;
        let max_seq = t.max(nm);
        let table = self.rope.table(max_seq);
        for b in &self.blocks {
            if let Some(p) = &b.partial {
                // across frequency, one sequence per frame
                let mut s = vec![0.0f32; f * c];
                for tt in 0..t {
                    for ff in 0..f {
                        for cc in 0..c {
                            s[ff * c + cc] = x[(cc * f + ff) * t + tt];
                        }
                    }
                    block(&mut s, f, &p.attn_f, &p.ff_f, &self.rope, &table);
                    for ff in 0..f {
                        for cc in 0..c {
                            x[(cc * f + ff) * t + tt] = s[ff * c + cc];
                        }
                    }
                }
                // across time, one sequence per frequency
                let mut s = vec![0.0f32; t * c];
                for ff in 0..f {
                    for tt in 0..t {
                        for cc in 0..c {
                            s[tt * c + cc] = x[(cc * f + ff) * t + tt];
                        }
                    }
                    block(&mut s, t, &p.attn_t, &p.ff_t, &self.rope, &table);
                    for tt in 0..t {
                        for cc in 0..c {
                            x[(cc * f + ff) * t + tt] = s[tt * c + cc];
                        }
                    }
                }
            }
            let (y, fo) = b.conv.apply(&x, f, t);
            x = y;
            f = fo;
            c = b.conv.out;
        }
        // b c f t -> b t (c f)
        let w = c * f;
        let mut flat = vec![0.0f32; t * w];
        for tt in 0..t {
            for cc in 0..c {
                for ff in 0..f {
                    flat[tt * w + cc * f + ff] = x[(cc * f + ff) * t + tt];
                }
            }
        }
        if w != self.proj.inp {
            // Checked when the model is built; kept so a mismatch can never read past a row.
            return (vec![-1000.0; t], vec![-1000.0; t]);
        }
        let mut h = self.proj.apply(&flat, t);
        for (a, fw) in &self.layers {
            block(&mut h, t, a, fw, &self.rope, &table);
        }
        let h = rms_norm(&h, t, &self.norm);
        let o = self.head.apply(&h, t);
        let mut beat = Vec::with_capacity(t);
        let mut down = Vec::with_capacity(t);
        for tt in 0..t {
            let (b, d) = (o[2 * tt], o[2 * tt + 1]);
            beat.push(if self.sum_head { b + d } else { b });
            down.push(d);
        }
        (beat, down)
    }
}

pub const CHUNK: usize = 1500;
pub const BORDER: usize = 6;

/// Frame logits for a whole song: the official `split_predict_aggregate` with chunks of 1500
/// frames, a 6-frame border dropped on each side, the last chunk moved to end at the end of
/// the song, and earlier chunks winning where they overlap (`keep_first`).
pub fn predict(model: &BeatThis, spect: &[f32], n: usize) -> (Vec<f32>, Vec<f32>) {
    let nm = super::mel::N_MELS;
    let mut beat = vec![-1000.0f32; n];
    let mut down = vec![-1000.0f32; n];
    if n == 0 {
        return (beat, down);
    }
    let step = (CHUNK - 2 * BORDER) as isize;
    let (b, c, len) = (BORDER as isize, CHUNK as isize, n as isize);
    let mut starts: Vec<isize> = Vec::new();
    let mut s = -b;
    while s < len - b {
        starts.push(s);
        s += step;
    }
    if len > step {
        let last = starts.len() - 1;
        starts[last] = len - (c - b);
    }
    let mut done = vec![false; n];
    for &s in &starts {
        let lo = s.max(0);
        let hi = (s + c).min(len);
        let left = (-s).max(0) as usize;
        let right = (b.min(s + c - len)).max(0) as usize;
        let rows = left + (hi - lo) as usize + right;
        let mut chunk = vec![0.0f32; rows * nm];
        chunk[left * nm..(left + (hi - lo) as usize) * nm].copy_from_slice(&spect[lo as usize * nm..hi as usize * nm]);
        let (cb, cd) = model.forward(&chunk, rows);
        if rows <= 2 * BORDER {
            continue;
        }
        for k in 0..rows - 2 * BORDER {
            let pos = s + b + k as isize;
            if pos >= 0 && pos < len && !done[pos as usize] {
                beat[pos as usize] = cb[BORDER + k];
                down[pos as usize] = cd[BORDER + k];
                done[pos as usize] = true;
            }
        }
    }
    (beat, down)
}
