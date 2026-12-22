//! RFC 8785 canonical JSON for the integer-only subset used by artifacts (spec 04 sec 5).

use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JcsError {
    /// Floats are forbidden in canonical artifacts.
    Float(String),
    /// Integer outside ±(2^53 − 1); encode it as a string instead.
    Unsafe(String),
}

impl fmt::Display for JcsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JcsError::Float(n) => write!(f, "floats are forbidden in canonical artifacts: {n}"),
            JcsError::Unsafe(n) => write!(
                f,
                "integer outside I-JSON safe range, encode as string: {n}"
            ),
        }
    }
}
impl std::error::Error for JcsError {}

/// Canonical bytes of a JSON value.
pub fn jcs(v: &Value) -> Result<Vec<u8>, JcsError> {
    let mut out = String::new();
    enc(v, &mut out)?;
    Ok(out.into_bytes())
}

/// Canonical string of a JSON value.
pub fn jcs_string(v: &Value) -> Result<String, JcsError> {
    let mut out = String::new();
    enc(v, &mut out)?;
    Ok(out)
}

fn enc(v: &Value, out: &mut String) -> Result<(), JcsError> {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if i.unsigned_abs() > crate::MAX_SAFE_INT as u64 {
                    return Err(JcsError::Unsafe(n.to_string()));
                }
                out.push_str(&i.to_string());
            } else if n.as_u64().is_some() {
                return Err(JcsError::Unsafe(n.to_string()));
            } else {
                return Err(JcsError::Float(n.to_string()));
            }
        }
        Value::String(s) => enc_str(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                enc(x, out)?;
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut keys: Vec<(&String, Vec<u16>)> =
                m.keys().map(|k| (k, k.encode_utf16().collect())).collect();
            keys.sort_by(|a, b| a.1.cmp(&b.1));
            out.push('{');
            for (i, (k, _)) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                enc_str(k, out);
                out.push(':');
                enc(&m[k.as_str()], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// JCS string escaping: `"` `\` and C0 controls only; everything else literal UTF-8.
fn enc_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn det02_vector() {
        let v = json!({"b": [3, 1, 2], "a": {"z": true, "y": null}, "é": "x", "A": -5});
        assert_eq!(
            jcs_string(&v).unwrap(),
            "{\"A\":-5,\"a\":{\"y\":null,\"z\":true},\"b\":[3,1,2],\"é\":\"x\"}"
        );
    }

    #[test]
    fn det02_floats_rejected() {
        let v: Value = serde_json::from_str("{\"x\": 1.5}").unwrap();
        assert!(matches!(jcs(&v), Err(JcsError::Float(_))));
        let v: Value = serde_json::from_str("{\"x\": 1.0}").unwrap();
        assert!(matches!(jcs(&v), Err(JcsError::Float(_))));
        let v: Value = serde_json::from_str("[9007199254740992]").unwrap();
        assert!(matches!(jcs(&v), Err(JcsError::Unsafe(_))));
        let v: Value = serde_json::from_str("[18446744073709551615]").unwrap();
        assert!(matches!(jcs(&v), Err(JcsError::Unsafe(_))));
    }

    #[test]
    fn utf16_key_order() {
        // U+FF61 (BMP, high) sorts after U+1F600 (surrogate D83D) in UTF-16 order, the reverse of UTF-8 order.
        let v = json!({"\u{ff61}": 1, "\u{1f600}": 2});
        assert_eq!(jcs_string(&v).unwrap(), "{\"\u{1f600}\":2,\"\u{ff61}\":1}");
    }

    #[test]
    fn control_escapes() {
        let v = json!("a\u{1}b\n\"\\\u{7f}");
        assert_eq!(jcs_string(&v).unwrap(), "\"a\\u0001b\\n\\\"\\\\\u{7f}\"");
    }
}
