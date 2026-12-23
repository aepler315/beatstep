//! Jump tables and the beat-locked jump solver (spec 09 sec 5, 10 sec 5.3).

use std::collections::BTreeMap;

use crate::profile::{PhysicsProfile, U};
use crate::sim::{step, Body, Input, Tiles, Void};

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
    flight(p, hold, max_drop_tiles, usize::MAX).0
}

/// A jump table's flight still falling at `max_fall` after [`TABLE_CUT_SAMPLES`] samples keeps only
/// those: every later sample moves down by `max_fall`, so landings below follow exactly.
pub const TABLE_CUT_SAMPLES: usize = 4096;

/// Most samples a [`JumpTable`] keeps across all its holds (about 96 MB); past that it drops its
/// cached flights and recomputes them on demand, with the same results.
pub const MAX_TABLE_SAMPLES: usize = 4 * MAX_FLIGHT_SAMPLES;

/// Most holds a [`JumpTable`] keeps flights for at once; past that it drops them, like
/// [`MAX_TABLE_SAMPLES`]. An accepted profile can need 2^24 ticks of hold to stop rising, so
/// nothing is allocated per possible hold up front (SPEC-NOTES 45f).
pub const MAX_TABLE_HOLDS: usize = 1 << 16;

/// The samples a cut flight left out: they fall `v` units a tick, and the full flight (what
/// [`free_flight`] returns) has `len` samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tail {
    v: i64,
    len: usize,
}

/// [`free_flight`], cut once it falls steadily at `max_fall` with at least `cut_after` samples.
fn flight(p: &PhysicsProfile, hold: u32, max_drop_tiles: i64, cut_after: usize) -> (Vec<FlightSample>, Option<Tail>) {
    let mut b = Body::new(0, 0, true);
    b.vx = p.run_speed;
    if hold == 0 {
        // Walk-off: start just airborne with coyote spent so no jump can happen.
        b.grounded = false;
    }
    let bottom = -max_drop_tiles * U;
    // Above the void's kill plane the flight ends before the body could die, so a steady fall
    // stays steady until the end.
    let may_cut = bottom >= Void.kill_y();
    let mut out = Vec::new();
    let mut t = 0u32;
    loop {
        let held = hold > 0 && t < hold;
        let vy0 = b.vy;
        step(&mut b, p, &Void, Input::right(held));
        out.push(FlightSample { dx: b.x, dy: b.y, vy: b.vy });
        t += 1;
        if b.y < bottom || out.len() > MAX_FLIGHT_SAMPLES {
            return (out, None);
        }
        // No input from here on and vy clamped at max_fall: each later tick falls max_fall exactly.
        if may_cut && out.len() >= cut_after && t >= hold && b.buffer == 0 && vy0 == b.vy && b.vy == -p.max_fall {
            let v = p.max_fall as i64;
            // The uncut flight ends at the first sample below `bottom`, or after the sample guard.
            // Bounded before the cast, so 32-bit targets get the same length.
            let len = (out.len() as i64 + (b.y - bottom) / v + 1).min(MAX_FLIGHT_SAMPLES as i64 + 1) as usize;
            return (out, Some(Tail { v, len }));
        }
    }
}

/// First tick count (1-based) after the apex at which a falling body is at or below `dy_units`.
/// The world stops it exactly on the platform top that tick. `None` if the jump never gets that high.
/// A truncated trajectory (see [`is_truncated`]) that ends falling at terminal velocity is extended
/// exactly (no collision, constant `vy`); one truncated before that stays `None` (under-approximation).
pub fn landing_tick(traj: &[FlightSample], dy_units: i64) -> Option<u32> {
    landing_in(traj, None, dy_units)
}

/// [`landing_tick`] on the full flight of which `traj` keeps the samples before `tail`.
fn landing_in(traj: &[FlightSample], tail: Option<Tail>, dy_units: i64) -> Option<u32> {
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
    if let Some(tail) = tail {
        // The cut sample falls at `v` past the apex and is above `dy_units`.
        let last = traj[traj.len() - 1];
        let tick = traj.len() as i64 + (last.dy - dy_units + tail.v - 1) / tail.v;
        // A flight that hit the sample guard is extended without end, like a truncated one below.
        if tail.len > MAX_FLIGHT_SAMPLES || tick <= tail.len as i64 {
            return u32::try_from(tick).ok();
        }
        return None;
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

type Flight = (Vec<FlightSample>, Option<Tail>);

/// Lazily computed jump table: `hold → trajectory` (spec 09 sec 5). Flights are kept cut (see
/// [`TABLE_CUT_SAMPLES`]), for the holds asked for only, and within [`MAX_TABLE_SAMPLES`] and
/// [`MAX_TABLE_HOLDS`] in all.
pub struct JumpTable {
    pub profile: PhysicsProfile,
    pub max_drop_tiles: i64,
    pub full_hold: u32,
    cache: BTreeMap<u32, Flight>,
    /// Samples held in `cache`.
    stored: usize,
    /// The full flight [`JumpTable::get`] last returned for a cut entry (outside the budget: one
    /// flight at most, and only `get` fills it).
    full: Option<(u32, Vec<FlightSample>)>,
}

impl JumpTable {
    pub fn new(p: &PhysicsProfile, max_drop_tiles: i64) -> Self {
        let full_hold = full_hold_ticks(p);
        JumpTable { profile: *p, max_drop_tiles, full_hold, cache: BTreeMap::new(), stored: 0, full: None }
    }

    /// The kept samples of `hold`'s flight and what was cut from it.
    fn flight(&mut self, hold: u32) -> (&[FlightSample], Option<Tail>) {
        let h = hold.min(self.full_hold);
        if !self.cache.contains_key(&h) {
            let f = flight(&self.profile, h, self.max_drop_tiles + 2, TABLE_CUT_SAMPLES);
            if self.stored + f.0.len() > MAX_TABLE_SAMPLES || self.cache.len() >= MAX_TABLE_HOLDS {
                self.cache.clear();
                self.stored = 0;
            }
            self.stored += f.0.len();
            self.cache.insert(h, f);
        }
        let (traj, tail) = &self.cache[&h];
        (traj, *tail)
    }

    /// Samples the table holds now, over all holds.
    pub fn stored_samples(&self) -> usize {
        self.stored
    }

    /// Holds the table keeps a flight for now.
    pub fn stored_holds(&self) -> usize {
        self.cache.len()
    }

    /// Trajectory for `hold` in `0..=full_hold` (0 = walk-off), as [`free_flight`] gives it.
    pub fn get(&mut self, hold: u32) -> &[FlightSample] {
        let h = hold.min(self.full_hold);
        if self.flight(hold).1.is_none() {
            return self.cache[&h].0.as_slice();
        }
        if self.full.as_ref().is_none_or(|f| f.0 != h) {
            self.full = Some((h, free_flight(&self.profile, h, self.max_drop_tiles + 2)));
        }
        self.full.as_ref().unwrap().1.as_slice()
    }

    /// `L(h, Δy)`: landing tick for a hold and a height difference in tiles.
    pub fn landing(&mut self, hold: u32, dy_tiles: i64) -> Option<u32> {
        let (traj, tail) = self.flight(hold);
        landing_in(traj, tail, dy_tiles * U)
    }

    /// Apex in units for a hold.
    pub fn apex(&mut self, hold: u32) -> i64 {
        self.flight(hold).0.iter().map(|s| s.dy).max().unwrap_or(0)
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
        let (traj, tail) = table.flight(hold);
        let peak_tiles = traj.iter().map(|s| s.dy).max().unwrap_or(0).div_euclid(U);
        let top = dy_max_tiles.map_or(peak_tiles, |m| m.min(peak_tiles));
        for dy in dy_min_tiles..=top {
            let Some(land) = landing_in(traj, tail, dy * U) else { continue };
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

    /// The table keeps a slow fall cut and answers every landing, inside the flight and below its
    /// end, as the full flight does.
    #[test]
    fn cut_flights_land_like_full_ones() {
        let mut spec = PhysicsSpec::default_spec();
        spec.max_fall_tps = "0".into();
        let p = normalize(&spec).value.unwrap();
        // 8 tiles of drop ends the flight early (bounded); 20 tiles runs it into the sample guard.
        for drop in [8i64, 20] {
            let mut table = JumpTable::new(&p, drop);
            for h in [0u32, 1, 46, table.full_hold] {
                let full = free_flight(&p, h, drop + 2);
                assert_eq!(is_truncated(&full), drop == 20);
                for dy in [-drop - 40, -drop - 3, -drop - 2, -drop, -1, 0, 1, 3, 4] {
                    assert_eq!(table.landing(h, dy), landing_tick(&full, dy * U), "drop {drop} hold {h} dy {dy}");
                }
                assert_eq!(table.apex(h), full.iter().map(|s| s.dy).max().unwrap());
                assert_eq!(table.get(h), full.as_slice());
            }
            assert!(table.stored_samples() <= 4 * TABLE_CUT_SAMPLES);
        }
    }

    /// An accepted profile whose jump rises for 2^24 ticks: the table allocates nothing per
    /// possible hold (it used to hold `full_hold + 1` cache slots, 768 MiB, from `new`), keeps
    /// only the holds asked for, and answers as the full flights do.
    #[test]
    fn table_allocates_only_the_holds_asked_for() {
        let mut spec = PhysicsSpec::default_spec();
        spec.gravity_up_tps2 = "0".into();
        spec.jump_height_tiles = "1000000000000".into();
        let p = normalize(&spec).value.unwrap();
        let mut table = JumpTable::new(&p, 8);
        assert_eq!((p.gravity_up, table.full_hold), (1, 16_777_216));
        assert_eq!(table.stored_holds(), 0);
        let full = table.full_hold;
        let traj = free_flight(&p, full, 10);
        assert_eq!(table.apex(full), traj.iter().map(|s| s.dy).max().unwrap());
        assert_eq!(table.landing(full, 0), landing_tick(&traj, 0));
        assert_eq!(table.landing(1, 0), landing_tick(&free_flight(&p, 1, 10), 0));
        assert_eq!(table.stored_holds(), 2);
        assert!(table.stored_samples() <= MAX_TABLE_SAMPLES);
    }

    /// Past [`MAX_TABLE_SAMPLES`] the table drops its cached flights and recomputes them, with
    /// the same solver results as flights computed one by one.
    #[test]
    fn table_budget_keeps_solver_results() {
        let mut spec = PhysicsSpec::default_spec();
        spec.gravity_up_tps2 = "0".into();
        spec.gravity_down_tps2 = "0".into();
        spec.jump_height_tiles = "20".into();
        let p = normalize(&spec).value.unwrap();
        let mut table = JumpTable::new(&p, 8);
        let total: usize = (0..=table.full_hold).map(|h| free_flight(&p, h, 10).len()).sum();
        assert!(total > MAX_TABLE_SAMPLES, "{total} samples fit the budget, so this tests nothing");
        for (target, lo, hi) in [(400u32, -8i64, Some(8i64)), (3000, -2, Some(2)), (2500, 1, None)] {
            let got = solve_with_table(&mut table, target, lo, hi);
            assert!(table.stored_samples() <= MAX_TABLE_SAMPLES);
            let mut best: Option<((u32, i64, i64, i64), BeatJump)> = None;
            for hold in 1..=table.full_hold {
                let traj = free_flight(&p, hold, 10);
                let peak = traj.iter().map(|s| s.dy).max().unwrap().div_euclid(U);
                for dy in lo..=hi.map_or(peak, |m| m.min(peak)) {
                    let Some(land) = landing_tick(&traj, dy * U) else { continue };
                    let key = (land.abs_diff(target), -(hold as i64), dy.abs(), -dy);
                    if best.as_ref().is_none_or(|(k, _)| key < *k) {
                        best = Some((key, BeatJump { hold, dy_tiles: dy, land_ticks: land }));
                    }
                }
            }
            assert_eq!(got, best.map(|b| b.1), "target {target}");
        }
    }
}
