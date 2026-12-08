//! `PhysicsSpec` (authored, decimal strings) → `PhysicsProfile` (integers). Spec 09 sec 2.

use mpe_core::decimal::{parse_decimal, round_div};
use mpe_core::{Diag, Diagnostics, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const U: i64 = 65_536;
pub const R: i64 = 240;
/// Overflow-safety clamp for velocities and accelerations (units/tick, units/tick²).
pub const MAX_RATE: i64 = 1 << 24;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicsSpec {
    pub run_speed_tps: String,
    pub ground_accel_tps2: String,
    pub ground_decel_tps2: String,
    pub air_accel_tps2: String,
    pub gravity_up_tps2: String,
    pub gravity_down_tps2: String,
    pub gravity_release_mult: String,
    pub jump_height_tiles: String,
    pub max_fall_tps: String,
    pub coyote_ms: String,
    pub jump_buffer_ms: String,
    pub air_jumps: i64,
    pub hitbox_w_tiles: String,
    pub hitbox_h_tiles: String,
}

impl PhysicsSpec {
    pub fn default_spec() -> Self {
        PhysicsSpec {
            run_speed_tps: "8".into(),
            ground_accel_tps2: "120".into(),
            ground_decel_tps2: "160".into(),
            air_accel_tps2: "60".into(),
            gravity_up_tps2: "48".into(),
            gravity_down_tps2: "72".into(),
            gravity_release_mult: "3".into(),
            jump_height_tiles: "3.5".into(),
            max_fall_tps: "20".into(),
            coyote_ms: "80".into(),
            jump_buffer_ms: "100".into(),
            air_jumps: 0,
            hitbox_w_tiles: "0.75".into(),
            hitbox_h_tiles: "1.5".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicsProfile {
    pub run_speed: i32,
    pub ground_accel: i32,
    pub ground_decel: i32,
    pub air_accel: i32,
    pub gravity_up: i32,
    pub gravity_down: i32,
    pub gravity_release: i32,
    pub jump_velocity: i32,
    pub max_fall: i32,
    pub coyote_ticks: u16,
    pub jump_buffer_ticks: u16,
    pub air_jumps: u8,
    pub hitbox_w: i32,
    pub hitbox_h: i32,
}

pub const PHYSICS_VERSION: &str = "mpe-physics/1.0.0";

impl PhysicsProfile {
    /// The artifact form (`schemas/physics-profile.schema.json`) with its content id.
    pub fn to_artifact(&self) -> Value {
        let mut v = serde_json::to_value(self).unwrap();
        let m = v.as_object_mut().unwrap();
        m.insert("schema".into(), json!("mpe.physics/1"));
        m.insert("units_per_tile".into(), json!(U));
        m.insert("tick_hz".into(), json!(R));
        m.insert("normalizer_version".into(), json!(PHYSICS_VERSION));
        mpe_core::ids::with_id(&v).expect("profile is integer-only")
    }

    /// Read a profile artifact (extra fields ignored).
    pub fn from_artifact(v: &Value) -> Result<Self, String> {
        serde_json::from_value(v.clone()).map_err(|e| e.to_string())
    }

    pub fn id(&self) -> String {
        self.to_artifact()["id"].as_str().unwrap().to_string()
    }
}

/// Apex height (units) of a full-hold jump with launch velocity `v` and rising gravity `g` (closed form of
/// the reference loop: `n = (v−1) div g` rising ticks, apex `n·v − g·n(n+1)/2`).
pub fn apex_units(v: i64, g: i64) -> i64 {
    if v <= 0 || g <= 0 {
        return 0;
    }
    let n = ((v - 1) / g) as i128;
    let (v, g) = (v as i128, g as i128);
    (n * v - g * n * (n + 1) / 2) as i64
}

/// Authored magnitudes above this many units (tiles, tiles/s, ms, ...) are saturated before any
/// conversion. Every field's clamp is reached long before this, so the result is the same clamped
/// profile, while the i128 conversions below cannot overflow (SPEC-NOTES).
const MAX_AUTHORED: i128 = 1_000_000_000_000;

struct Norm<'a> {
    diags: &'a mut Diagnostics,
    errors: bool,
}

impl Norm<'_> {
    fn dec(&mut self, field: &str, s: &str) -> (i128, i128) {
        match parse_decimal(s) {
            Ok((num, den)) if num.unsigned_abs() > MAX_AUTHORED.unsigned_abs() * den.unsigned_abs() => {
                let sat = if num < 0 { -MAX_AUTHORED } else { MAX_AUTHORED };
                self.diags.push(
                    Diag::warning("PHY_CLAMPED", format!("{field} magnitude above {MAX_AUTHORED}; treated as {sat}"))
                        .at(field),
                );
                (sat, 1)
            }
            Ok(v) => v,
            Err(e) => {
                // A bad number cannot be turned into physics; that is an error (the tileset loader falls back).
                self.diags.push(Diag::error("PHY_BAD_NUMBER", e.to_string()).at(field));
                self.errors = true;
                (0, 1)
            }
        }
    }

    fn clamp(&mut self, field: &str, v: i128, lo: i128, hi: i128) -> i64 {
        if v < lo || v > hi {
            let c = v.clamp(lo, hi);
            self.diags.push(Diag::warning("PHY_CLAMPED", format!("{field} = {v} clamped to {c}")).at(field));
            c as i64
        } else {
            v as i64
        }
    }

    fn range(&mut self, field: &str, (n, d): (i128, i128), lo: (i128, i128), hi: (i128, i128)) {
        // n/d < lo.0/lo.1  <=>  n·lo.1 < lo.0·d  (all denominators positive)
        if n * lo.1 < lo.0 * d || n * hi.1 > hi.0 * d {
            self.diags
                .push(Diag::warning("PHY_OUT_OF_RANGE", format!("{field} is outside the recommended range")).at(field));
        }
    }
}

/// Normalize an authored spec. Never fails except on an unparseable number.
pub fn normalize(spec: &PhysicsSpec) -> Outcome<PhysicsProfile> {
    let mut diags = Vec::new();
    let mut n = Norm { diags: &mut diags, errors: false };
    let (u, r) = (U as i128, R as i128);
    let rate = MAX_RATE as i128;

    let d_run = n.dec("run_speed_tps", &spec.run_speed_tps);
    let d_ga = n.dec("ground_accel_tps2", &spec.ground_accel_tps2);
    let d_gd = n.dec("ground_decel_tps2", &spec.ground_decel_tps2);
    let d_aa = n.dec("air_accel_tps2", &spec.air_accel_tps2);
    let d_gu = n.dec("gravity_up_tps2", &spec.gravity_up_tps2);
    let d_gdn = n.dec("gravity_down_tps2", &spec.gravity_down_tps2);
    let d_rel = n.dec("gravity_release_mult", &spec.gravity_release_mult);
    let d_jh = n.dec("jump_height_tiles", &spec.jump_height_tiles);
    let d_mf = n.dec("max_fall_tps", &spec.max_fall_tps);
    let d_coy = n.dec("coyote_ms", &spec.coyote_ms);
    let d_buf = n.dec("jump_buffer_ms", &spec.jump_buffer_ms);
    let d_hw = n.dec("hitbox_w_tiles", &spec.hitbox_w_tiles);
    let d_hh = n.dec("hitbox_h_tiles", &spec.hitbox_h_tiles);
    if n.errors {
        return Outcome::fail(diags);
    }

    let speed = |(a, b): (i128, i128)| round_div(a * u, b * r);
    let accel = |(a, b): (i128, i128)| round_div(a * u, b * r * r);
    let ticks = |(a, b): (i128, i128)| round_div(a * r, b * 1000);
    let units = |(a, b): (i128, i128)| round_div(a * u, b);

    let run_speed = n.clamp("run_speed_tps", speed(d_run), 0, rate);
    let ground_accel = n.clamp("ground_accel_tps2", accel(d_ga), 0, rate);
    let ground_decel = n.clamp("ground_decel_tps2", accel(d_gd), 0, rate);
    let air_accel = n.clamp("air_accel_tps2", accel(d_aa), 0, rate);
    let gravity_up = n.clamp("gravity_up_tps2", accel(d_gu), 1, rate);
    let gravity_down = n.clamp("gravity_down_tps2", accel(d_gdn), 1, rate);
    let gravity_release = n.clamp("gravity_release_mult", round_div(gravity_up as i128 * d_rel.0, d_rel.1), 1, rate);
    let max_fall = n.clamp("max_fall_tps", speed(d_mf), 1, rate);
    let coyote_ticks = n.clamp("coyote_ms", ticks(d_coy), 0, 2400);
    let jump_buffer_ticks = n.clamp("jump_buffer_ms", ticks(d_buf), 0, 2400);
    let air_jumps = n.clamp("air_jumps", spec.air_jumps as i128, 0, 8);
    let hitbox_w = n.clamp("hitbox_w_tiles", units(d_hw), 1, 64 * u);
    let hitbox_h = n.clamp("hitbox_h_tiles", units(d_hh), 1, 64 * u);

    // Smallest launch velocity whose discrete full-hold apex reaches the authored height.
    let target = units(d_jh).max(0);
    let max_apex = apex_units(MAX_RATE, gravity_up);
    // Compare in i128 before narrowing so a huge target cannot wrap past the cap.
    let target = if target > max_apex as i128 {
        n.diags.push(
            Diag::warning("PHY_CLAMPED", "jump_height_tiles too high for the velocity cap").at("jump_height_tiles"),
        );
        max_apex
    } else {
        target as i64
    };
    let (mut lo, mut hi) = (1i64, MAX_RATE);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if apex_units(mid, gravity_up) >= target {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let jump_velocity = lo;

    if run_speed == 0 {
        n.diags
            .push(Diag::warning("PHY_NO_RUN", "run speed is 0; levels will be vertical free play").at("run_speed_tps"));
    }
    // Recommended ranges [design] (09 sec 2.1).
    n.range("run_speed_tps", d_run, (3, 1), (20, 1));
    n.range("jump_height_tiles", d_jh, (3, 2), (8, 1));
    n.range("gravity_up_tps2", d_gu, (10, 1), (200, 1));
    // gravity down >= gravity up / 2
    if d_gdn.0 * d_gu.1 * 2 < d_gu.0 * d_gdn.1 {
        n.diags.push(
            Diag::warning("PHY_OUT_OF_RANGE", "gravity_down_tps2 is below half of gravity_up_tps2")
                .at("gravity_down_tps2"),
        );
    }
    n.range("gravity_release_mult", d_rel, (1, 1), (6, 1));
    n.range("max_fall_tps", d_mf, (5, 1), (60, 1));
    n.range("coyote_ms", d_coy, (0, 1), (200, 1));
    n.range("jump_buffer_ms", d_buf, (0, 1), (250, 1));
    n.range("hitbox_w_tiles", d_hw, (1, 4), (1, 1));
    n.range("hitbox_h_tiles", d_hh, (1, 2), (3, 1));
    if spec.air_jumps > 2 {
        n.diags.push(Diag::warning("PHY_OUT_OF_RANGE", "air_jumps is outside the recommended range").at("air_jumps"));
    }

    let p = PhysicsProfile {
        run_speed: run_speed as i32,
        ground_accel: ground_accel as i32,
        ground_decel: ground_decel as i32,
        air_accel: air_accel as i32,
        gravity_up: gravity_up as i32,
        gravity_down: gravity_down as i32,
        gravity_release: gravity_release as i32,
        jump_velocity: jump_velocity as i32,
        max_fall: max_fall as i32,
        coyote_ticks: coyote_ticks as u16,
        jump_buffer_ticks: jump_buffer_ticks as u16,
        air_jumps: air_jumps as u8,
        hitbox_w: hitbox_w as i32,
        hitbox_h: hitbox_h as i32,
    };
    Outcome::ok(p, diags)
}

/// Normalize the default spec (no diagnostics expected).
pub fn default_profile() -> PhysicsProfile {
    normalize(&PhysicsSpec::default_spec()).value.expect("default spec normalizes")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(spec: &mut PhysicsSpec, field: &str, v: &str) {
        let s = match field {
            "run_speed_tps" => &mut spec.run_speed_tps,
            "ground_accel_tps2" => &mut spec.ground_accel_tps2,
            "ground_decel_tps2" => &mut spec.ground_decel_tps2,
            "air_accel_tps2" => &mut spec.air_accel_tps2,
            "gravity_up_tps2" => &mut spec.gravity_up_tps2,
            "gravity_down_tps2" => &mut spec.gravity_down_tps2,
            "gravity_release_mult" => &mut spec.gravity_release_mult,
            "jump_height_tiles" => &mut spec.jump_height_tiles,
            "max_fall_tps" => &mut spec.max_fall_tps,
            "coyote_ms" => &mut spec.coyote_ms,
            "jump_buffer_ms" => &mut spec.jump_buffer_ms,
            "hitbox_w_tiles" => &mut spec.hitbox_w_tiles,
            "hitbox_h_tiles" => &mut spec.hitbox_h_tiles,
            _ => unreachable!(),
        };
        *s = v.to_string();
    }

    const FIELDS: [&str; 13] = [
        "run_speed_tps",
        "ground_accel_tps2",
        "ground_decel_tps2",
        "air_accel_tps2",
        "gravity_up_tps2",
        "gravity_down_tps2",
        "gravity_release_mult",
        "jump_height_tiles",
        "max_fall_tps",
        "coyote_ms",
        "jump_buffer_ms",
        "hitbox_w_tiles",
        "hitbox_h_tiles",
    ];

    #[test]
    fn huge_decimals_clamp_without_overflow() {
        for f in FIELDS {
            for v in ["999999999999999999999999999999.999999", "-999999999999999999999999999999.999999"] {
                let mut spec = PhysicsSpec::default_spec();
                set(&mut spec, f, v);
                let out = normalize(&spec);
                assert!(out.value.is_some(), "{f} = {v}");
                assert!(out.diags.iter().any(|d| d.code == "PHY_CLAMPED" && d.path == f), "{f}");
            }
        }
        // Every field huge at once (also exercises the gravity ratio check).
        let mut spec = PhysicsSpec::default_spec();
        for f in FIELDS {
            set(&mut spec, f, "999999999999999999999999999999.999999");
        }
        assert!(normalize(&spec).value.is_some());
    }

    #[test]
    fn jump_height_above_i64_target_is_capped() {
        // 2^48 tiles is a target of exactly 2^64 units: it must clamp to the cap, not wrap to 0.
        let mut huge = PhysicsSpec::default_spec();
        huge.jump_height_tiles = "281474976710656".into();
        let out = normalize(&huge);
        assert!(out.diags.iter().any(|d| d.code == "PHY_CLAMPED" && d.path == "jump_height_tiles"));
        let mut big = PhysicsSpec::default_spec();
        big.jump_height_tiles = "1000000000".into();
        let capped = normalize(&big).value.unwrap().jump_velocity;
        assert_eq!(out.value.unwrap().jump_velocity, capped);
        assert_eq!(capped as i64, MAX_RATE);
    }
}
