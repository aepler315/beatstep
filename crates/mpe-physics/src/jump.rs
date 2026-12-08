//! Jump tables and the beat-locked jump solver (spec 09 sec 5, 10 sec 5.3).

use crate::profile::{PhysicsProfile, U};
use crate::sim::{step, Body, Input, Void};

/// Ticks until a held jump stops rising; holding longer changes nothing.
pub fn full_hold_ticks(p: &PhysicsProfile) -> u32 {
    let (v, g) = (p.jump_velocity as i64, p.gravity_up as i64);
    if v <= 0 {
        return 0;
    }
    // smallest t with v − t·g <= 0
    ((v + g - 1) / g) as u32
}

/// One sample of a free flight after takeoff: position relative to the takeoff point, and vy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlightSample {
    pub dx: i64,
    pub dy: i64,
    pub vy: i32,
}

/// Resource guard: a free flight stops after this many samples plus one even if it has not fallen
/// through the requested drop yet (very slow-fall profiles). See [`is_truncated`].
pub const MAX_FLIGHT_SAMPLES: usize = 1_000_000;

/// True when `free_flight` stopped at the sample guard instead of at the requested drop.
pub fn is_truncated(traj: &[FlightSample]) -> bool {
    traj.len() > MAX_FLIGHT_SAMPLES
}

/// Trajectory of a jump from flat ground at full run speed with no collision.
/// Element `i` is the state after tick `i` (tick 0 is the jump tick). `hold` counts the jump tick.
/// `hold = 0` is a walk-off: running off a ledge without jumping.
pub fn free_flight(p: &PhysicsProfile, hold: u32, max_drop_tiles: i64) -> Vec<FlightSample> {
    let mut b = Body::new(0, 0, true);
    b.vx = p.run_speed;
    if hold == 0 {
        // Walk-off: start just airborne with coyote spent so no jump can happen.
        b.grounded = false;
    }
    let mut out = Vec::new();
    let mut t = 0u32;
    loop {
        let held = hold > 0 && t < hold;
        step(&mut b, p, &Void, Input::right(held));
        out.push(FlightSample { dx: b.x, dy: b.y, vy: b.vy });
        t += 1;
        if b.y < -max_drop_tiles * U || out.len() > MAX_FLIGHT_SAMPLES {
            return out;
        }
    }
}

/// First tick count (1-based) after the apex at which a falling body is at or below `dy_units`.
/// The world stops it exactly on the platform top that tick. `None` if the jump never gets that high.
/// A truncated trajectory (see [`is_truncated`]) that ends falling at terminal velocity is extended
/// exactly (no collision, constant `vy`); one truncated before that stays `None` (under-approximation).
pub fn landing_tick(traj: &[FlightSample], dy_units: i64) -> Option<u32> {
    let peak = traj.iter().map(|s| s.dy).max()?;
    if dy_units > peak {
        return None;
    }
    let mut passed_apex = false;
    for (i, s) in traj.iter().enumerate() {
        if s.vy <= 0 {
            passed_apex = true;
        }
        if passed_apex && s.dy <= dy_units {
            return Some(i as u32 + 1);
        }
    }
    if passed_apex && is_truncated(traj) {
        let (prev, last) = (traj[traj.len() - 2], traj[traj.len() - 1]);
        // In the void, an unchanged falling vy means it is clamped at max_fall and stays there.
        if last.vy < 0 && prev.vy == last.vy {
            let v = -(last.vy as i64);
            let extra = (last.dy - dy_units + v - 1) / v;
            return u32::try_from(traj.len() as i64 + extra).ok();
        }
    }
    None
}

/// Lazily computed jump table: `hold → trajectory` (spec 09 sec 5).
pub struct JumpTable {
    pub profile: PhysicsProfile,
    pub max_drop_tiles: i64,
    pub full_hold: u32,
    cache: Vec<Option<Vec<FlightSample>>>,
}

impl JumpTable {
    pub fn new(p: &PhysicsProfile, max_drop_tiles: i64) -> Self {
        let full_hold = full_hold_ticks(p);
        JumpTable { profile: *p, max_drop_tiles, full_hold, cache: vec![None; full_hold as usize + 1] }
    }

    /// Trajectory for `hold` in `0..=full_hold` (0 = walk-off).
    pub fn get(&mut self, hold: u32) -> &[FlightSample] {
        let h = hold.min(self.full_hold) as usize;
        if self.cache[h].is_none() {
            self.cache[h] = Some(free_flight(&self.profile, h as u32, self.max_drop_tiles + 2));
        }
        self.cache[h].as_deref().unwrap()
    }

    /// `L(h, Δy)`: landing tick for a hold and a height difference in tiles.
    pub fn landing(&mut self, hold: u32, dy_tiles: i64) -> Option<u32> {
        landing_tick(self.get(hold), dy_tiles * U)
    }

    /// Apex in units for a hold.
    pub fn apex(&mut self, hold: u32) -> i64 {
        self.get(hold).iter().map(|s| s.dy).max().unwrap_or(0)
    }
}

/// Result of the beat-locked solver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeatJump {
    pub hold: u32,
    pub dy_tiles: i64,
    pub land_ticks: u32,
}

/// Best `(hold, Δy, landing tick)` for a target flight time. Minimizes `|land − target|`; ties go to the
/// larger hold, then smaller `|Δy|`, then higher `Δy` (matches `physics_ref.solve_beat_jump`).
pub fn solve_beat_jump(
    p: &PhysicsProfile,
    flight_target: u32,
    dy_min_tiles: i64,
    dy_max_tiles: Option<i64>,
) -> Option<BeatJump> {
    let mut table = JumpTable::new(p, -dy_min_tiles);
    solve_with_table(&mut table, flight_target, dy_min_tiles, dy_max_tiles)
}

pub fn solve_with_table(
    table: &mut JumpTable,
    flight_target: u32,
    dy_min_tiles: i64,
    dy_max_tiles: Option<i64>,
) -> Option<BeatJump> {
    let mut best: Option<((u32, i64, i64, i64), BeatJump)> = None;
    for hold in 1..=table.full_hold {
        let traj = table.get(hold);
        let peak_tiles = traj.iter().map(|s| s.dy).max().unwrap_or(0).div_euclid(U);
        let top = dy_max_tiles.map_or(peak_tiles, |m| m.min(peak_tiles));
        for dy in dy_min_tiles..=top {
            let Some(land) = landing_tick(traj, dy * U) else { continue };
            let key = (land.abs_diff(flight_target), -(hold as i64), dy.abs(), -dy);
            if best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, BeatJump { hold, dy_tiles: dy, land_ticks: land }));
            }
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{normalize, PhysicsSpec};

    #[test]
    fn truncated_slow_fall_still_lands() {
        // max_fall_tps = 0 normalizes to 1 unit/tick: the 12-tile drop takes about a million ticks.
        let mut spec = PhysicsSpec::default_spec();
        spec.max_fall_tps = "0".into();
        let p = normalize(&spec).value.unwrap();
        let mut table = JumpTable::new(&p, 12);
        assert!(is_truncated(table.get(92)));
        // Reference: step the body without any sample cap.
        let mut b = Body::new(0, 0, true);
        b.vx = p.run_speed;
        let (mut t, mut passed_apex) = (0u32, false);
        let expect = loop {
            step(&mut b, &p, &Void, Input::right(t < 92));
            t += 1;
            passed_apex |= b.vy <= 0;
            if passed_apex && b.y <= -12 * U {
                break t;
            }
        };
        assert!(expect as usize > MAX_FLIGHT_SAMPLES);
        assert_eq!(table.landing(92, -12), Some(expect));
    }
}
