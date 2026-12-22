//! Content ids and seed derivation (spec 04 sec 4–5, 03 sec 2).

use crate::jcs::{jcs, JcsError};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn sha256_hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in d.iter() {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// `"sha256:" + hex(SHA-256(JCS(artifact without its top-level "id" field)))`.
pub fn content_id(v: &Value) -> Result<String, JcsError> {
    let bytes = match v {
        Value::Object(m) if m.contains_key("id") => {
            let mut m2 = m.clone();
            m2.remove("id");
            jcs(&Value::Object(m2))?
        }
        _ => jcs(v)?,
    };
    Ok(format!("sha256:{}", sha256_hex(&bytes)))
}

/// Return `v` with its `id` field set to its content id.
pub fn with_id(v: &Value) -> Result<Value, JcsError> {
    let id = content_id(v)?;
    let mut out = v.clone();
    if let Value::Object(m) = &mut out {
        m.insert("id".into(), Value::String(id));
    }
    Ok(out)
}

/// `"sha256:abc…"` → `"abc…"`; a bare hex string passes through.
pub fn strip_id_prefix(id: &str) -> &str {
    id.strip_prefix("sha256:").unwrap_or(id)
}

fn hex_decode(h: &str) -> Vec<u8> {
    assert!(h.len().is_multiple_of(2), "hex key must have even length");
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).expect("hex key must be hex"))
        .collect()
}

/// Domain-separated PRNG seed `(initstate, initseq)` for `Pcg32`.
///
/// `d = SHA-256("mpe/seed/v1\0" || hex-decoded key || ascii(domain) || 0x00 || u32_be(index))`.
/// `key` may carry the `sha256:` prefix.
pub fn derive_seed(key: &str, domain: &str, index: u32) -> (u64, u64) {
    let mut h = Sha256::new();
    h.update(b"mpe/seed/v1\x00");
    h.update(hex_decode(strip_id_prefix(key)));
    h.update(domain.as_bytes());
    h.update([0u8]);
    h.update(index.to_be_bytes());
    let d = h.finalize();
    let a = u64::from_be_bytes(d[0..8].try_into().unwrap());
    let b = u64::from_be_bytes(d[8..16].try_into().unwrap());
    (a, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn vector_content_id() {
        let v = json!({"b": [3, 1, 2], "a": {"z": true, "y": null}, "é": "x", "A": -5});
        assert_eq!(
            content_id(&v).unwrap(),
            "sha256:49e12dd9078766eba39709a53c9af09ac410e5e1d41f668523649603328b19b1"
        );
        let mut w = v.clone();
        w["id"] = json!("sha256:whatever");
        assert_eq!(content_id(&w).unwrap(), content_id(&v).unwrap());
    }
}
