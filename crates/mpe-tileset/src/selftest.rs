//! Determinism lines for tilesets (14 sec 2.7): the three ids of a package and the skin of the
//! difficulty-3 fixture level, hashed as canonical JSON. Native and wasm print the same lines.

use mpe_core::content_id;
use serde_json::Value;

/// `tileset.{name}.*` and `skin.{name}.d3` lines for one package.
pub fn tileset_lines(name: &str, bytes: &[u8], fixtures: &[(String, Value)]) -> Vec<String> {
    let r = crate::load(bytes);
    let Some(ts) = r.value else {
        let codes: Vec<&str> = r.diags.iter().map(|d| d.code.as_str()).collect();
        return vec![format!("tileset.{name}.load ERROR:{}", codes.join(","))];
    };
    let mut out = vec![
        format!("tileset.{name}.package {}", ts.package_sha256),
        format!("tileset.{name}.physics {}", ts.physics_id),
        format!("tileset.{name}.rules {}", ts.rules_id),
    ];
    for (d, lv) in mpe_gen::selftest::fixture_levels(fixtures, 3..=3) {
        let line = match lv {
            Some((level, _)) => match crate::skin(&level, &ts).value {
                Some(s) => content_id(&s).unwrap_or_else(|e| format!("ERROR:{e}")),
                None => "ERROR".into(),
            },
            None => "ERROR:no level".into(),
        };
        out.push(format!("skin.{name}.d{d} {line}"));
    }
    out
}
