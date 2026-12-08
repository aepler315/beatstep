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
