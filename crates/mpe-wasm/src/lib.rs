//! Browser / Node facade. Every function takes and returns JSON strings so the JS side never
//! touches engine numbers directly.

use mpe_core::selftest;
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// Version string of the core compiled into this module.
#[wasm_bindgen]
pub fn core_version() -> String {
    mpe_core::CORE_VERSION.to_string()
}

/// Determinism lines for `[[name, artifactJson], ...]` (same function the native CLI calls).
#[wasm_bindgen]
pub fn determinism_lines(fixtures_json: &str) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(fixtures_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fixtures = Vec::new();
    for pair in v.as_array().ok_or_else(|| JsValue::from_str("expected an array of [name, artifact]"))? {
        let name = pair[0].as_str().unwrap_or("").to_string();
        fixtures.push((name, pair[1].clone()));
    }
    let mut lines = mpe_physics::selftest::physics_lines();
    lines.extend(mpe_gen::selftest::gen_lines(&fixtures));
    Ok(selftest::determinism_lines_with(lines, &fixtures).join("\n"))
}

/// Check `vectors/detcore.json` content. Returns a JSON array of failure messages.
#[wasm_bindgen]
pub fn check_detcore_vectors(json: &str) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(serde_json::to_string(&selftest::check_detcore_vectors(&v)).unwrap())
}

/// Content id of a JSON artifact (`sha256:…`).
#[wasm_bindgen]
pub fn content_id(json: &str) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    mpe_core::content_id(&v).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Run `n` physics ticks on the sample level (for the wasm performance check). Returns the final x.
#[wasm_bindgen]
pub fn bench_physics(n: u32) -> f64 {
    use mpe_physics::sim::{step, Body, GridWorld, Input};
    let p = mpe_physics::default_profile();
    let g = mpe_physics::selftest::sample_grid();
    let w = GridWorld::new(&g);
    let mut r = mpe_core::Pcg32::new(1, 2);
    let inputs: Vec<Input> =
        (0..4096).map(|_| Input { left: r.below(8) == 0, right: r.below(4) != 0, jump: r.below(5) == 0 }).collect();
    let mut b = Body::new(mpe_physics::U, 0, true);
    for i in 0..n {
        step(&mut b, &p, &w, inputs[(i & 4095) as usize]);
        if b.dead {
            b = Body::new(mpe_physics::U, 0, true);
        }
    }
    b.x as f64
}

/// Ingest report for a file's bytes (see `mpe_ingest::ingest_report`), as JSON.
#[wasm_bindgen]
pub fn ingest_report(bytes: &[u8], name: &str) -> String {
    mpe_ingest::ingest_report(bytes, Some(name)).to_string()
}

/// Determinism lines for one audio file (same as `mpe-cli determinism-check`), joined by `\n`.
#[wasm_bindgen]
pub fn audio_lines(name: &str, bytes: &[u8]) -> String {
    mpe_beat::selftest::audio_lines(name, bytes).join("\n")
}

/// Determinism lines for one tileset package (same function the native CLI calls).
#[wasm_bindgen]
pub fn tileset_lines(fixtures_json: &str, name: &str, bytes: &[u8]) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(fixtures_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let fixtures: Vec<(String, Value)> = v
        .as_array()
        .ok_or_else(|| JsValue::from_str("expected an array of [name, artifact]"))?
        .iter()
        .map(|p| (p[0].as_str().unwrap_or("").to_string(), p[1].clone()))
        .collect();
    Ok(mpe_tileset::selftest::tileset_lines(name, bytes, &fixtures).join("\n"))
}

/// The validation report of a `.mptiles` package (`mpe.tileset-report/1`, or the diagnostics
/// alone when it does not load).
#[wasm_bindgen]
pub fn tileset_report(bytes: &[u8]) -> String {
    let r = mpe_tileset::load(bytes);
    let v = match r.value {
        Some(ts) => ts.summary(&r.diags),
        None => serde_json::json!({"diagnostics": r.diags}),
    };
    serde_json::to_string(&v).unwrap()
}

/// The skin of a level (`mpe.skin/1`) with a tileset package. Solid, one-way and hazard roles
/// the package has no art for are drawn with the tiles of `default_bytes`, the default tileset's
/// package (11 sec 8); bytes that do not load fill nothing. Returns `{skin, diagnostics}`.
#[wasm_bindgen]
pub fn skin_level(level_json: &str, bytes: &[u8], default_bytes: &[u8]) -> Result<String, JsValue> {
    let level: Value = serde_json::from_str(level_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let s = mpe_tileset::skin::skin_package(&level, bytes, default_bytes);
    Ok(serde_json::json!({"skin": s.value, "diagnostics": s.diags}).to_string())
}
