//! Weights file for the neural tier (`.mpnn`): our own container, made from the official
//! checkpoint by `tools/nn/convert_beat_this.py` (05 sec 7).
//!
//! Layout: `b"MPNN"`, `u32` format version (1), `u32` header length, the header (UTF-8 JSON),
//! zero padding to a multiple of 4, then the tensors as little-endian `f32`.
//! Header: `{"schema": "mpe.nn-weights/1", "model": "beat_this", "name": ..., "tensors":
//! [{"name", "shape", "offset"}]}` with `offset` counted in `f32` values from the data start.

use serde_json::Value;
use std::collections::BTreeMap;

pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

pub struct Weights {
    pub name: String,
    pub sha256: String,
    /// The header, including `hparams` copied from the checkpoint when the converter had them.
    pub header: Value,
    pub tensors: BTreeMap<String, Tensor>,
}

pub const MAGIC: &[u8; 4] = b"MPNN";

impl Weights {
    /// Parses a weights file. The caller checks the hash first (`load_verified`).
    pub fn parse(bytes: &[u8]) -> Result<Weights, String> {
        let u32_at = |o: usize| -> Result<u32, String> {
            bytes
                .get(o..o + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .ok_or_else(|| "the weights file is cut short".to_string())
        };
        if bytes.len() < 12 || &bytes[0..4] != MAGIC {
            return Err("not a weights file".into());
        }
        if u32_at(4)? != 1 {
            return Err("unknown weights format version".into());
        }
        let hl = u32_at(8)? as usize;
        let head_end = 12usize.checked_add(hl).ok_or("the weights header is cut short")?;
        let head = bytes.get(12..head_end).ok_or("the weights header is cut short")?;
        let h: Value = serde_json::from_slice(head).map_err(|e| format!("weights header: {e}"))?;
        if h["schema"] != "mpe.nn-weights/1" || h["model"] != "beat_this" {
            return Err("the weights file is not a Beat This model".into());
        }
        let start = head_end.div_ceil(4) * 4;
        let data = bytes.get(start..).ok_or("no tensor data")?;
        let n_vals = data.len() / 4;
        let mut tensors = BTreeMap::new();
        for t in h["tensors"].as_array().ok_or("no tensor list")? {
            let name = t["name"].as_str().ok_or("tensor without a name")?.to_string();
            let shape: Vec<usize> = t["shape"]
                .as_array()
                .ok_or("tensor without a shape")?
                .iter()
                .map(|v| v.as_u64().and_then(|x| usize::try_from(x).ok()).ok_or("bad shape"))
                .collect::<Result<_, _>>()?;
            let off = t["offset"].as_u64().and_then(|x| usize::try_from(x).ok()).ok_or("tensor without an offset")?;
            // checked: a tampered shape must be an error, not an overflow panic
            let len = shape
                .iter()
                .try_fold(1usize, |n, &d| n.checked_mul(d))
                .ok_or_else(|| format!("tensor {name} has more values than any file can hold"))?;
            if off.checked_add(len).is_none_or(|e| e > n_vals) {
                return Err(format!("tensor {name} runs past the end of the file"));
            }
            let vals: Vec<f32> = (off..off + len)
                .map(|i| f32::from_le_bytes([data[4 * i], data[4 * i + 1], data[4 * i + 2], data[4 * i + 3]]))
                .collect();
            // a NaN or infinity would run through inference and come out as a beat grid
            // (`peaks` keeps NaN logits) instead of a refusal and the classic fallback
            if let Some(i) = vals.iter().position(|v| !v.is_finite()) {
                return Err(format!("tensor {name} holds a value that is not a finite number (index {i})"));
            }
            tensors.insert(name, Tensor { shape, data: vals });
        }
        Ok(Weights {
            name: h["name"].as_str().unwrap_or("").to_string(),
            sha256: mpe_core::sha256_hex(bytes),
            header: h,
            tensors,
        })
    }

    pub fn get(&self, name: &str) -> Result<&Tensor, String> {
        self.tensors.get(name).ok_or_else(|| format!("the weights have no tensor {name}"))
    }

    /// Writes a weights file (tests and the converter's Rust twin).
    pub fn write(name: &str, hparams: Value, tensors: &[(String, Vec<usize>, Vec<f32>)]) -> Vec<u8> {
        let mut off = 0usize;
        let list: Vec<Value> = tensors
            .iter()
            .map(|(n, s, d)| {
                let v = serde_json::json!({"name": n, "shape": s, "offset": off});
                off += d.len();
                v
            })
            .collect();
        let head = serde_json::to_vec(&serde_json::json!({
            "schema": "mpe.nn-weights/1", "model": "beat_this", "name": name, "hparams": hparams, "tensors": list,
        }))
        .unwrap();
        let mut out = Vec::new();
        out.extend(MAGIC);
        out.extend(1u32.to_le_bytes());
        out.extend((head.len() as u32).to_le_bytes());
        out.extend(&head);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        for (_, _, d) in tensors {
            for v in d {
                out.extend(v.to_le_bytes());
            }
        }
        out
    }
}

/// The SHA-256 of the released weights this build trusts (05 sec 7, BEAT-11). `None` until a
/// converted `small0` file has been hashed: the official download host cannot be reached
/// from the build environment, so the pin is set by `tools/nn/convert_beat_this.py --pin`.
pub const PINNED_SHA256: Option<&str> = None;

/// Checks the file against the expected hash, then parses it.
pub fn load_verified(bytes: &[u8], expected_sha256: &str) -> Result<Weights, String> {
    let got = mpe_core::sha256_hex(bytes);
    if got != expected_sha256 {
        return Err(format!("the weights file's hash {got} is not the expected {expected_sha256}"));
    }
    Weights::parse(bytes)
}

/// Shapes of a Beat This model, for random test weights (`random`).
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub stem_dim: usize,
    pub head_dim: usize,
    pub transformer_dim: usize,
    pub n_layers: usize,
}

/// A weights file with the official tensor names and shapes for `shape`, filled from a seeded
/// generator. For tests, parity checks against the reference and timing; it detects nothing.
pub fn random(name: &str, shape: Shape, seed: u64) -> Vec<u8> {
    let mut r = mpe_core::Pcg32::new(seed, 0x6e6e);
    let mut uni = move |a: f32| (r.next_u32() as f32 / 4_294_967_296.0 * 2.0 - 1.0) * a;
    let mut t: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
    let mut put = |n: String, s: Vec<usize>, f: &mut dyn FnMut() -> f32| {
        let len = s.iter().product();
        let d = (0..len).map(|_| f()).collect();
        t.push((n, s, d));
    };
    type Put<'a> = dyn FnMut(String, Vec<usize>, &mut dyn FnMut() -> f32) + 'a;
    fn bn(put: &mut Put, uni: &mut dyn FnMut(f32) -> f32, p: &str, c: usize) {
        put(format!("{p}.weight"), vec![c], &mut || 1.0 + uni(0.1));
        put(format!("{p}.bias"), vec![c], &mut || uni(0.1));
        put(format!("{p}.running_mean"), vec![c], &mut || uni(0.2));
        put(format!("{p}.running_var"), vec![c], &mut || 1.0 + uni(0.5));
    }
    fn lin(put: &mut Put, uni: &mut dyn FnMut(f32) -> f32, p: &str, o: usize, i: usize, bias: bool) {
        let a = 1.0 / (i as f32).sqrt();
        put(format!("{p}.weight"), vec![o, i], &mut || uni(a));
        if bias {
            put(format!("{p}.bias"), vec![o], &mut || uni(a));
        }
    }
    fn attn(put: &mut Put, uni: &mut dyn FnMut(f32) -> f32, p: &str, d: usize, hd: usize) {
        let h = d / hd;
        put(format!("{p}.norm.gamma"), vec![d], &mut || 1.0 + uni(0.1));
        lin(put, uni, &format!("{p}.to_qkv"), 3 * h * hd, d, false);
        lin(put, uni, &format!("{p}.to_gates"), h, d, true);
        lin(put, uni, &format!("{p}.to_out.0"), d, h * hd, false);
    }
    fn ff(put: &mut Put, uni: &mut dyn FnMut(f32) -> f32, p: &str, d: usize) {
        put(format!("{p}.net.0.gamma"), vec![d], &mut || 1.0 + uni(0.1));
        lin(put, uni, &format!("{p}.net.1"), 4 * d, d, true);
        lin(put, uni, &format!("{p}.net.4"), d, 4 * d, true);
    }
    let (sd, hd, td) = (shape.stem_dim, shape.head_dim, shape.transformer_dim);
    {
        let mut put = |n: String, s: Vec<usize>, f: &mut dyn FnMut() -> f32| put(n, s, f);
        bn(&mut put, &mut uni, "frontend.stem.bn1d", 128);
        let a = 1.0 / (12.0f32).sqrt();
        put("frontend.stem.conv2d.weight".into(), vec![sd, 1, 4, 3], &mut || uni(a));
        bn(&mut put, &mut uni, "frontend.stem.bn2d", sd);
        let mut d = sd;
        for b in 0..3 {
            let p = format!("frontend.blocks.{b}.partial");
            attn(&mut put, &mut uni, &format!("{p}.attnF"), d, hd);
            ff(&mut put, &mut uni, &format!("{p}.ffF"), d);
            attn(&mut put, &mut uni, &format!("{p}.attnT"), d, hd);
            ff(&mut put, &mut uni, &format!("{p}.ffT"), d);
            let a = 1.0 / ((d * 6) as f32).sqrt();
            put(format!("frontend.blocks.{b}.conv2d.weight"), vec![2 * d, d, 2, 3], &mut || uni(a));
            bn(&mut put, &mut uni, &format!("frontend.blocks.{b}.norm"), 2 * d);
            d *= 2;
        }
        lin(&mut put, &mut uni, "frontend.linear", td, d * 4, true);
        for l in 0..shape.n_layers {
            attn(&mut put, &mut uni, &format!("transformer_blocks.layers.{l}.0"), td, hd);
            ff(&mut put, &mut uni, &format!("transformer_blocks.layers.{l}.1"), td);
        }
        put("transformer_blocks.norm.gamma".into(), vec![td], &mut || 1.0 + uni(0.1));
        lin(&mut put, &mut uni, "task_heads.beat_downbeat_lin", 2, td, true);
    }
    Weights::write(
        name,
        serde_json::json!({"stem_dim": sd, "head_dim": hd, "transformer_dim": td, "n_layers": shape.n_layers, "sum_head": true, "random_seed": seed}),
        &t,
    )
}
