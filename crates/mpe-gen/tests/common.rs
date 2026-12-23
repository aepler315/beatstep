#![allow(dead_code)]
use mpe_gen::{GenInput, GenOutput, GenParams, TileRules};
use mpe_physics::PhysicsProfile;
use serde_json::Value;

pub fn fixture(name: &str) -> Value {
    let p = format!("{}/../../corpus/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))).unwrap()
}

pub fn physics() -> PhysicsProfile {
    PhysicsProfile::from_artifact(&fixture("physics_default")).unwrap()
}

pub fn gen_with(
    beats: &Value,
    structure: &Value,
    p: &PhysicsProfile,
    rules: &TileRules,
    params: &GenParams,
) -> GenOutput {
    let bid = beats["id"].as_str().unwrap_or("sha256:00").to_string();
    let sid = structure["id"].as_str().unwrap_or("sha256:00").to_string();
    let pid = p.id();
    let inp = GenInput {
        beats,
        beats_id: &bid,
        structure,
        structure_id: &sid,
        override_id: None,
        physics: p,
        physics_id: &pid,
        rules,
        params,
        check_softlocks: true,
        transfer: None,
    };
    let out = mpe_gen::generate(&inp);
    out.value.unwrap_or_else(|| panic!("{:?}", out.diags))
}

pub fn gen(d: u8, salt: u32) -> GenOutput {
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    gen_with(&fixture("beats_click_120"), &fixture("structure_ABABCB"), &p, &rules, &GenParams::with(d, salt))
}

pub use mpe_gen::synth::{synth_beats, synth_structure};
