//! Determinism lines (spec 04): the same functions run on native and wasm.

use mpe_songgen::{render, Truth};
use serde_json::{json, Value};

/// A beat artifact made from a tier-2.2 song's truth (beats, downbeats, intensity), so the
/// structure stage can be run and measured on its own.
pub fn oracle_beats(pcm: &[f32], t: &Truth) -> Value {
    let meter: Vec<usize> = t.beats.iter().map(|_| t.meter).collect();
    let inten = mpe_beat::intensity(pcm, &t.beats, &[], &meter);
    let mut v = json!({
        "schema": "mpe.beats/1", "beats": t.beats, "downbeats": t.downbeats,
        "beat_intensity": inten, "free_regions": [],
    });
    v["id"] = mpe_core::content_id(&v).unwrap_or_default().into();
    v
}

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap_or("none").to_string()
}

/// `(structure.songgen.<seed>.<form>, id)` for one rendered tier-2.2 song on oracle beats.
pub fn structure_lines() -> Vec<(String, String)> {
    let (seed, form) = (21, "AABB");
    let song = render(seed, form);
    let beats = oracle_beats(&song.pcm, &song.truth);
    let f = mpe_beat::frontend::analyze(&song.pcm);
    let st = crate::analyze_with_features(&f, &song.pcm, &beats, &[]);
    vec![(format!("structure.songgen.{seed}.{form}"), st.value.as_ref().map(id).unwrap_or("none".into()))]
}

/// `audio <name> meta|pcm|fingerprint|beats|structure <id>` for one file.
pub fn audio_lines(name: &str, bytes: &[u8]) -> Vec<String> {
    let ing = mpe_ingest::ingest_bytes(bytes, Some(name));
    let Some(ing) = ing.value else {
        return vec![format!("audio {name} meta none")];
    };
    let mut out = vec![
        format!("audio {name} meta {}", id(&ing.meta)),
        format!("audio {name} pcm {}", mpe_ingest::pcm_sha256(&ing.canonical.pcm)),
        mpe_fingerprint::selftest::audio_line(name, &ing.canonical.pcm),
    ];
    let b = mpe_beat::analyze_beats(&ing.canonical, &mpe_beat::BeatParams::default());
    match b.value {
        Some(a) => {
            out.push(format!("audio {name} beats {}", id(&a.artifact)));
            let st = crate::analyze_structure(&ing.canonical, &a.artifact, &[]);
            out.push(format!("audio {name} structure {}", st.value.as_ref().map(id).unwrap_or("none".into())));
        }
        None => out.push(format!("audio {name} beats none")),
    }
    out.push(mpe_beat::selftest::nn_line(name, &ing.canonical));
    out
}
