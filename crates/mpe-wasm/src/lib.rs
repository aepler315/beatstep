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
    let v: Value =
        serde_json::from_str(fixtures_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fixtures = Vec::new();
    for pair in v
        .as_array()
        .ok_or_else(|| JsValue::from_str("expected an array of [name, artifact]"))?
    {
        let name = pair[0].as_str().unwrap_or("").to_string();
        fixtures.push((name, pair[1].clone()));
    }
    Ok(selftest::determinism_lines(&fixtures).join("\n"))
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
