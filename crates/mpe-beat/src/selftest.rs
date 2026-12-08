//! Determinism lines for audio items: same function on native and wasm.

use serde_json::Value;

/// `audio <name> meta <id>`, `audio <name> pcm <sha>`, `audio <name> beats <id>` for one file.
pub fn audio_lines(name: &str, bytes: &[u8]) -> Vec<String> {
    let ing = mpe_ingest::ingest_bytes(bytes, Some(name));
    let Some(ing) = ing.value else {
        return vec![format!("audio {name} meta none")];
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or("none").to_string();
    let mut out = vec![
        format!("audio {name} meta {}", id(&ing.meta)),
        format!("audio {name} pcm {}", mpe_ingest::pcm_sha256(&ing.canonical.pcm)),
    ];
    let b = crate::analyze_beats(&ing.canonical, &crate::BeatParams::default());
    out.push(match b.value {
        Some(a) => format!("audio {name} beats {}", id(&a.artifact)),
        None => format!("audio {name} beats none"),
    });
    out
}

/// Neural-tier determinism line (DET-05): a small model with seeded random weights through
/// the whole neural path (log-mel, network, chunking, peaks, meter), so native and wasm must
/// agree on every bit. The weights detect nothing; the line checks arithmetic only.
pub fn nn_line(name: &str, a: &mpe_ingest::CanonicalAudio) -> String {
    let shape = crate::nn::weights::Shape { stem_dim: 16, head_dim: 16, transformer_dim: 64, n_layers: 2 };
    let bytes = crate::nn::weights::random("determinism", shape, 5);
    let model = crate::nn::Weights::parse(&bytes).and_then(|w| crate::nn::BeatThis::from_weights(&w));
    let id = model.ok().and_then(|m| {
        let p = crate::BeatParams { tier: crate::Tier::Neural };
        crate::analyze_beats_with(a, &p, Some(&m))
            .value
            .map(|x| x.artifact["id"].as_str().unwrap_or("none").to_string())
    });
    format!("audio {name} nn-beats {}", id.unwrap_or_else(|| "none".into()))
}
