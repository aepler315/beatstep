//! Determinism lines for the generator (04 sec 6): one level per difficulty from the corpus
//! fixtures, hashed as canonical JSON.

use crate::{generate, GenInput, GenParams, TileRules};
use mpe_core::content_id;
use mpe_physics::PhysicsProfile;
use serde_json::Value;

/// `gen.d{d}.level` and `gen.d{d}.report` lines when the click, structure and physics fixtures
/// are present; nothing otherwise.
pub fn gen_lines(fixtures: &[(String, Value)]) -> Vec<(String, String)> {
    fixture_levels(fixtures, 1..=5)
        .into_iter()
        .flat_map(|(d, r)| match r {
            Some((level, report)) => {
                let h = |v: &Value| content_id(v).unwrap_or_else(|e| format!("ERROR:{e}"));
                vec![(format!("gen.d{d}.level"), h(&level)), (format!("gen.d{d}.report"), h(&report))]
            }
            None => vec![(format!("gen.d{d}.level"), "ERROR".into())],
        })
        .collect()
}

/// The level and report for each difficulty from the click, structure and physics fixtures
/// (salt 0). Empty when a fixture is missing.
#[allow(clippy::type_complexity)]
pub fn fixture_levels(
    fixtures: &[(String, Value)],
    difficulties: std::ops::RangeInclusive<u8>,
) -> Vec<(u8, Option<(Value, Value)>)> {
    let get = |n: &str| fixtures.iter().find(|f| f.0 == n).map(|f| &f.1);
    let (Some(beats), Some(st), Some(phys)) = (get("beats_click_120"), get("structure_ABABCB"), get("physics_default"))
    else {
        return Vec::new();
    };
    let Ok(p) = PhysicsProfile::from_artifact(phys) else {
        return difficulties.map(|d| (d, None)).collect();
    };
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let bid = beats["id"].as_str().unwrap_or("").to_string();
    let sid = st["id"].as_str().unwrap_or("").to_string();
    let mut out = Vec::new();
    for d in difficulties {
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
            transfer: None,
        });
        out.push((d, r.value.map(|o| (o.level, o.report))));
    }
    out
}
