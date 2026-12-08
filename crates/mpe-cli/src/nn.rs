//! Neural-tier commands (05 sec 7): random test weights, activation dumps for the parity
//! reference (`tools/nn/reference.py`) and loading a weights file for `analyze`.

use mpe_beat::nn;
use serde_json::json;

/// Loads a weights file. With a pinned hash (`nn::PINNED_SHA256`) or one given in
/// `MPE_NN_SHA256`, a file whose hash differs is refused (BEAT-11); with neither, the file is
/// used with a warning that names its hash.
pub fn load(path: &str) -> Result<nn::BeatThis, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let expected = std::env::var("MPE_NN_SHA256").ok().or(nn::PINNED_SHA256.map(str::to_string));
    let w = match expected {
        Some(h) => nn::load_verified(&bytes, &h.to_ascii_lowercase())?,
        None => {
            let w = nn::Weights::parse(&bytes)?;
            eprintln!(
                "warning: {path} is not checked against a pinned hash (sha256 {}); set MPE_NN_SHA256 to check it",
                w.sha256
            );
            w
        }
    };
    nn::BeatThis::from_weights(&w)
}

/// The model named by `MPE_NN_WEIGHTS`, if set.
pub fn from_env() -> Result<Option<nn::BeatThis>, String> {
    match std::env::var("MPE_NN_WEIGHTS") {
        Ok(p) if !p.is_empty() => load(&p).map(Some),
        _ => Ok(None),
    }
}

/// `nn-random-weights <out.mpnn> [stem head dim layers seed]`
pub fn cmd_random(args: &[String]) -> Result<(), String> {
    let out = args.get(1).ok_or("nn-random-weights needs an output path")?;
    let num = |i: usize, d: usize| -> Result<usize, String> {
        args.get(i).map_or(Ok(d), |s| s.parse().map_err(|_| format!("'{s}' is not a whole number")))
    };
    let shape = nn::weights::Shape {
        stem_dim: num(2, 32)?,
        head_dim: num(3, 32)?,
        transformer_dim: num(4, 128)?,
        n_layers: num(5, 6)?,
    };
    let seed = num(6, 1)? as u64;
    let bytes = nn::weights::random("random", shape, seed);
    std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    println!("{}", mpe_core::sha256_hex(&bytes));
    Ok(())
}

/// `nn-activations <weights.mpnn> <audio> <out.json> [pcm.f32]`: the log-mel spectrogram and
/// the frame logits, and optionally the canonical PCM as raw little-endian `f32`.
pub fn cmd_activations(args: &[String]) -> Result<(), String> {
    let (Some(wp), Some(ap), Some(out)) = (args.get(1), args.get(2), args.get(3)) else {
        return Err("nn-activations needs a weights file, an audio file and an output path".into());
    };
    let model = load(wp)?;
    let pcm = crate::canonical(ap)?.pcm;
    if let Some(pp) = args.get(4) {
        let raw: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(pp, raw).map_err(|e| format!("{pp}: {e}"))?;
    }
    let t0 = std::time::Instant::now();
    let (frames, mel) = nn::mel::log_mel(&pcm);
    let (beat, downbeat) = nn::model::predict(&model, &mel, frames);
    eprintln!("{ap}: {frames} frames, network {:.2} s", t0.elapsed().as_secs_f64());
    let v = json!({
        "weights_sha256": model.weights_sha256, "frames": frames, "mel": mel, "beat": beat, "downbeat": downbeat,
    });
    std::fs::write(out, serde_json::to_string(&v).unwrap()).map_err(|e| format!("{out}: {e}"))
}
