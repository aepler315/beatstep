//! Determinism lines for the generator (04 sec 6): one level per difficulty from the corpus
//! fixtures, hashed as canonical JSON.

use crate::{generate, GenInput, GenParams, TileRules};
use mpe_core::content_id;
use mpe_physics::PhysicsProfile;
use serde_json::Value;

/// `gen.d{d}.level` and `gen.d{d}.report` lines when the click, structure and physics fixtures
/// are present; nothing otherwise.
pub fn gen_lines(fixtures: &[(String, Value)]) -> Vec<(String, String)> {
    let get = |n: &str| fixtures.iter().find(|f| f.0 == n).map(|f| &f.1);
    let (Some(beats), Some(st), Some(phys)) = (get("beats_click_120"), get("structure_ABABCB"), get("physics_default"))
    else {
        return Vec::new();
    };
    let Ok(p) = PhysicsProfile::from_artifact(phys) else {
        return vec![("gen.error".into(), "physics fixture does not load".into())];
    };
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let bid = beats["id"].as_str().unwrap_or("").to_string();
    let sid = st["id"].as_str().unwrap_or("").to_string();
    let mut out = Vec::new();
    for d in 1..=5u8 {
        let params = GenParams::with(d, 0);
        let r = generate(&GenInput {
            beats,
            beats_id: &bid,
            structure: st,
            structure_id: &sid,
            override_id: None,
            physics: &p,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
        });
        match r.value {
            Some(o) => {
                let h = |v: &Value| content_id(v).unwrap_or_else(|e| format!("ERROR:{e}"));
                out.push((format!("gen.d{d}.level"), h(&o.level)));
                out.push((format!("gen.d{d}.report"), h(&o.report)));
            }
            None => out.push((format!("gen.d{d}.level"), "ERROR".into())),
        }
    }
    out
}
