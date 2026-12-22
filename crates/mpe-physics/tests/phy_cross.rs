//! PHY-10: Rust vs spec/reference/physics_ref.py on 1 000 random profiles, levels and input scripts.
//! The case generator mirrors tools/gen_physics_cross.py exactly (same Pcg32 draws in the same order).

use mpe_core::{content_id, jcs, sha256_hex, Pcg32};
use mpe_physics::sim::{step, Body, Input, SetWorld};
use mpe_physics::{normalize, PhysicsSpec, U};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn make_case(i: u64) -> (PhysicsSpec, SetWorld, Vec<Input>) {
    let mut r = Pcg32::new(9000 + i, 77);
    let spec = PhysicsSpec {
        run_speed_tps: format!("{}.{}", r.below(20) + 1, r.below(10)),
        ground_accel_tps2: format!("{}", r.below(200) + 1),
        ground_decel_tps2: format!("{}", r.below(200) + 1),
        air_accel_tps2: format!("{}.{}", r.below(150) + 1, r.below(10)),
        gravity_up_tps2: format!("{}", r.below(150) + 10),
        gravity_down_tps2: format!("{}", r.below(150) + 10),
        gravity_release_mult: format!("{}.{}", r.below(5) + 1, r.below(10)),
        jump_height_tiles: format!("{}.{:02}", r.below(7) + 1, r.below(100)),
        max_fall_tps: format!("{}", r.below(50) + 5),
        coyote_ms: format!("{}", r.below(200)),
        jump_buffer_ms: format!("{}", r.below(250)),
        air_jumps: r.below(3) as i64,
        hitbox_w_tiles: format!("0.{}", r.below(9) + 1),
        hitbox_h_tiles: format!("{}.{}", r.below(2) + 1, r.below(10)),
    };
    let mut w = SetWorld::new();
    let mut occupied = BTreeSet::new();
    for tx in -5i64..60 {
        let k = r.below(10);
        if k == 0 {
            continue;
        }
        if k == 1 {
            w.oneway.insert((tx, -1))
        } else {
            w.solid.insert((tx, -1))
        };
        occupied.insert((tx, -1));
    }
    for _ in 0..30 {
        let tx = r.below(60) as i64 - 5;
        let ty = r.below(8) as i64;
        let kind = r.below(3);
        if occupied.contains(&(tx, ty)) || ((0..=3).contains(&tx) && (0..=3).contains(&ty)) {
            continue;
        }
        occupied.insert((tx, ty));
        match kind {
            0 => w.solid.insert((tx, ty)),
            1 => w.oneway.insert((tx, ty)),
            _ => w.hazard.insert((tx, ty)),
        };
    }
    let mut inputs = Vec::new();
    while inputs.len() < 400 {
        let n = r.below(40) + 1;
        let left = r.below(4) == 0;
        let right = r.below(3) != 0;
        let jump = r.below(3) == 0;
        for _ in 0..n {
            inputs.push(Input { left, right, jump });
        }
    }
    inputs.truncate(400);
    (spec, w, inputs)
}

#[test]
fn phy10_matches_python_reference() {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/vectors/physics_cross.json");
    let want: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let results = want["results"].as_array().unwrap();
    assert_eq!(results.len(), 1000);
    for (i, exp) in results.iter().enumerate() {
        let (spec, w, inputs) = make_case(i as u64);
        let out = normalize(&spec);
        let prof = out.value.unwrap_or_else(|| panic!("case {i}: {:?}", out.diags));
        assert!(
            !out.diags.iter().any(|d| d.code == "PHY_CLAMPED"),
            "case {i}: random ranges must avoid clamps so the reference agrees"
        );
        assert_eq!(
            content_id(&serde_json::to_value(prof).unwrap()).unwrap(),
            exp["profile_id"].as_str().unwrap(),
            "case {i} profile"
        );
        let mut b = Body::new(U, 0, true);
        let mut trace = Vec::with_capacity(400);
        for (t, &inp) in inputs.iter().enumerate() {
            step(&mut b, &prof, &w, inp);
            let s = b.snapshot();
            trace.push(json!([t, s[0], s[1], s[2], s[3], s[4], b.dead as i64]));
        }
        assert_eq!(trace.last().unwrap(), &exp["final"], "case {i} final row");
        assert_eq!(
            sha256_hex(&jcs(&Value::Array(trace)).unwrap()),
            exp["trace_sha256"].as_str().unwrap(),
            "case {i} trace"
        );
    }
}
