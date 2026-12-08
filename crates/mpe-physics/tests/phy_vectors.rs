//! PHY-01..09 against spec/vectors/physics.json and direct boundary checks.

use mpe_core::{jcs, sha256_hex};
use mpe_physics::jump::{free_flight, full_hold_ticks, landing_tick, solve_beat_jump};
use mpe_physics::sim::{overlaps_solid, step, Body, Input, SetWorld};
use mpe_physics::{normalize, PhysicsProfile, PhysicsSpec, U};
use serde_json::{json, Value};

fn vectors() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/vectors/physics.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn default() -> PhysicsProfile {
    let v = vectors();
    let spec: PhysicsSpec = serde_json::from_value(v["default_spec"].clone()).unwrap();
    let out = normalize(&spec);
    assert!(out.diags.is_empty(), "{:?}", out.diags);
    out.value.unwrap()
}

#[test]
fn phy01_normalize_default() {
    let v = vectors();
    assert_eq!(serde_json::to_value(default()).unwrap(), v["default_profile"]);
}

#[test]
fn phy02_apex() {
    let p = default();
    assert_eq!(full_hold_ticks(&p), 92);
    let apex = |h| free_flight(&p, h, 12).iter().map(|s| s.dy).max().unwrap();
    assert_eq!(apex(92), 229411);
    assert_eq!(apex(1), 78151);
}

#[test]
fn phy03_landing() {
    let p = default();
    assert_eq!(landing_tick(&free_flight(&p, 92, 12), 0), Some(167));
    assert_eq!(landing_tick(&free_flight(&p, 1, 12), 0), Some(74));
}

#[test]
fn phy04_beat_jump_solves() {
    let p = default();
    let v = vectors();
    for (k, case) in v["beat_jump_solves"].as_object().unwrap() {
        let tgt = case["flight_target"].as_u64().unwrap() as u32;
        let s = solve_beat_jump(&p, tgt, -8, None).unwrap();
        assert_eq!(json!([s.hold, s.dy_tiles, s.land_ticks]), case["hold_dy_land"], "{k}");
    }
}

fn vector_world() -> SetWorld {
    let mut w = SetWorld::new();
    for tx in 0..20 {
        w.solid.insert((tx, -1));
    }
    for tx in 24..61 {
        w.solid.insert((tx, 0));
    }
    w
}

#[test]
fn phy05_golden_trace() {
    let p = default();
    let v = vectors();
    let w = vector_world();
    let mut b = Body::new(2 * U, 0, true);
    let mut trace = Vec::new();
    for t in 0..900i64 {
        let held = (520..520 + 92).contains(&t);
        step(&mut b, &p, &w, Input::right(held));
        let s = b.snapshot();
        trace.push(json!([t, s[0], s[1], s[2], s[3], s[4], b.dead as i64]));
    }
    let gt = &v["golden_trace"];
    assert_eq!(trace.last().unwrap(), &gt["final_row"]);
    assert_eq!(sha256_hex(&jcs(&Value::Array(trace)).unwrap()), gt["trace_sha256"].as_str().unwrap());
}

#[test]
fn phy06_takeoff_window() {
    let p = default();
    let w = vector_world();
    let mut survive = Vec::new();
    for jt in 300..=700i64 {
        let mut b = Body::new(2 * U, 0, true);
        for t in 0..900i64 {
            step(&mut b, &p, &w, Input::right((jt..jt + 92).contains(&t)));
        }
        if !b.dead {
            survive.push(jt);
        }
    }
    let got = json!([survive.first(), survive.last(), survive.len()]);
    assert_eq!(got, vectors()["golden_trace"]["takeoff_window_hold92"]);
}

#[test]
fn phy07_no_tunneling() {
    let mut r = mpe_core::Pcg32::new(707, 7);
    let p0 = default();
    for case in 0..10_000 {
        let mut p = p0;
        // Fast bodies up to the clamp scale (several tiles per tick).
        p.run_speed = r.range_i64(1, 8 * U) as i32;
        p.max_fall = r.range_i64(1, 8 * U) as i32;
        p.jump_velocity = r.range_i64(1, 8 * U) as i32;
        p.ground_accel = p.run_speed;
        p.air_accel = p.run_speed;
        p.gravity_down = r.range_i64(1, 4 * U) as i32;
        p.gravity_up = p.gravity_down;
        p.gravity_release = p.gravity_down;
        let mut w = SetWorld::new();
        w.kill_y = -1_000 * U;
        // 1-tile wall to the right or left, 1-tile floor below and ceiling above.
        let wall = r.range_i64(3, 30);
        let side = if r.below(2) == 0 { 1 } else { -1 };
        for ty in -50..50 {
            w.solid.insert((side * wall, ty));
        }
        let floor = -r.range_i64(1, 30);
        let ceil = r.range_i64(3, 30);
        for tx in -60..60 {
            w.solid.insert((tx, floor));
            w.solid.insert((tx, ceil));
        }
        let mut b = Body::new(0, 0, false);
        let jump_tick = r.below(5) as i64;
        for t in 0..200i64 {
            let inp = if side == 1 {
                Input::right(t >= jump_tick && t < jump_tick + 3)
            } else {
                Input::left(t >= jump_tick && t < jump_tick + 3)
            };
            step(&mut b, &p, &w, inp);
            assert!(!overlaps_solid(&b, &p, &w), "case {case} tick {t}: body inside a solid cell: {b:?}");
            if side == 1 {
                assert!(b.x + p.hitbox_w as i64 <= wall * U, "case {case}: passed the right wall");
            } else {
                assert!(b.x >= (-wall + 1) * U, "case {case}: passed the left wall");
            }
            assert!(b.y >= (floor + 1) * U, "case {case}: fell through the floor");
            assert!(b.y + p.hitbox_h as i64 <= ceil * U, "case {case}: went through the ceiling");
        }
    }
}

#[test]
fn phy08_one_way() {
    let p = default();
    // Land from above.
    let mut w = SetWorld::new();
    for tx in -5..10 {
        w.oneway.insert((tx, 2));
    }
    let mut b = Body::new(0, 6 * U, false);
    for _ in 0..200 {
        step(&mut b, &p, &w, Input::NONE);
    }
    assert!(b.grounded && b.y == 3 * U, "lands on one-way from above: {b:?}");
    // Pass from below: jump from the floor under a one-way row.
    let mut w = SetWorld::new();
    for tx in -5..10 {
        w.solid.insert((tx, -1));
        w.oneway.insert((tx, 2));
    }
    let mut b = Body::new(0, 0, true);
    let mut max_y = 0;
    for t in 0..300 {
        step(&mut b, &p, &w, Input { jump: t < 92, ..Input::NONE });
        max_y = max_y.max(b.y);
    }
    assert!(max_y > 3 * U, "passes up through one-way: max_y {max_y}");
    assert!(b.grounded && b.y == 3 * U, "then lands on top of it: {b:?}");
    // Sideways: a one-way column does not block horizontal motion.
    let mut w = SetWorld::new();
    for tx in -5..20 {
        w.solid.insert((tx, -1));
    }
    for ty in 0..4 {
        w.oneway.insert((5, ty));
    }
    let mut b = Body::new(0, 0, true);
    for _ in 0..200 {
        step(&mut b, &p, &w, Input::right(false));
    }
    assert!(b.x > 6 * U, "walks through one-way sideways: {b:?}");
}

/// Walk right off a ledge and press jump `k` ticks after leaving the ground.
fn jump_after_walkoff(p: &PhysicsProfile, k: i64) -> bool {
    let mut w = SetWorld::new();
    for tx in -10..3 {
        w.solid.insert((tx, -1));
    }
    let mut b = Body::new(0, 0, true);
    b.vx = p.run_speed;
    let mut left_at = None;
    for t in 0..400i64 {
        let press = left_at.is_some_and(|l| t == l + k);
        let before_vy = b.vy;
        step(&mut b, p, &w, Input::right(press));
        if press {
            return b.vy > 0 && before_vy <= 0;
        }
        if left_at.is_none() && !b.grounded {
            left_at = Some(t);
        }
    }
    false
}

/// Fall onto the floor and press jump `k` ticks before the first tick that starts on the ground
/// (the first tick a jump can act); true if a jump happens then.
fn buffered_jump(p: &PhysicsProfile, k: i64) -> bool {
    let mut w = SetWorld::new();
    for tx in -10..10 {
        w.solid.insert((tx, -1));
    }
    // Find the landing tick first.
    let mut b = Body::new(0, 5 * U, false);
    let mut land = 0;
    for t in 0..400i64 {
        step(&mut b, p, &w, Input::NONE);
        if b.grounded {
            land = t;
            break;
        }
    }
    let mut b = Body::new(0, 5 * U, false);
    let first_grounded = land + 1;
    for t in 0..=first_grounded {
        let press = t == first_grounded - k;
        step(&mut b, p, &w, Input { jump: press, ..Input::NONE });
    }
    b.vy > 0
}

#[test]
fn phy09_coyote_and_buffer() {
    let p = default();
    let c = p.coyote_ticks as i64;
    // Leaving the ground starts coyote at coyote_ticks; it is decremented once per airborne tick.
    let mut last_ok = -1;
    for k in 1..c + 5 {
        if jump_after_walkoff(&p, k) {
            last_ok = k;
        }
    }
    assert_eq!(last_ok, c, "last tick a coyote jump works");
    assert!(jump_after_walkoff(&p, c));
    assert!(!jump_after_walkoff(&p, c + 1));
    let bt = p.jump_buffer_ticks as i64;
    assert!(buffered_jump(&p, bt), "press jump_buffer_ticks before landing jumps");
    assert!(!buffered_jump(&p, bt + 1), "one tick earlier does not");
}
