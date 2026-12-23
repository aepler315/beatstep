//! Geometry search (10 sec 5–6): beat-locked jumps, window coverage, backtracking per section.

use crate::config::{Difficulty, GenParams, PitRule, Pits, TileRules};
use crate::plan::{Class, Plan, Planned, Verb};
use crate::world::{Col, HeightWorld, Runner, FLOOR_TY};
use mpe_core::decimal::round_div64;
use mpe_core::time::sample_to_tick;
use mpe_core::{derive_seed, Pcg32, TICK_HZ};
use mpe_physics::jump::solve_with_table;
use mpe_physics::sim::col;
use mpe_physics::{step, Body, Input, JumpTable, PhysicsProfile, Tiles, U};
use std::collections::BTreeSet;

/// Ticks of slack between the solver's landing and its target before trying an earlier target.
const LAND_SLACK: i64 = 8;
const SECTION_BUDGET: u32 = 2000;
/// Forgiveness in free play (10 sec 4.4), ms per side.
const FREE_WINDOW_MS: i64 = 400;
const FREE_PLATFORM_MIN: i64 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jump,
    Drop,
}

/// A placed action.
#[derive(Debug, Clone)]
pub struct Act {
    /// Index into `Plan::actions`.
    pub idx: usize,
    pub t: i64,
    pub verb: Verb,
    /// Flat fallback jump (no tiles of its own).
    pub flat: bool,
    pub class: Class,
    pub kind: Kind,
    pub dy: i64,
    pub hold: u32,
    pub land_tick: i64,
    pub land_ty: i64,
    pub takeoff_x: i64,
    pub early: i64,
    pub late: i64,
    /// Golden body at tick `t`, before the press.
    pub pre: Body,
    /// First column of the landing platform.
    pub a: i64,
    /// Latest landing tick over the sweep runs with holds in `h ± hold_tol` (sequencing, C6).
    pub lplus: i64,
    /// Latest landing tick over every sweep run, full hold included (landing coverage, C5).
    pub lreach: i64,
    /// Gap columns `[c0, c1]` and whether they hold a trench floor.
    pub pit: Option<(i64, i64, bool)>,
    /// Hold range the sweep tested at the edges.
    pub hold_min: u32,
    /// Longest hold sequencing counts on, `hold + hold_tol` capped at the full hold (C6).
    pub hold_seq: u32,
}

#[derive(Debug, Clone)]
pub struct State {
    pub cols: Vec<Col>,
    pub ty: i64,
    pub acts: Vec<Act>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cand {
    verb: Verb,
    class: Class,
    aopt: u8,
    flat: bool,
}

pub type Ban = (usize, Verb, i64);

pub struct Geo<'a> {
    pub p: &'a PhysicsProfile,
    pub table: JumpTable,
    pub runner: Runner,
    pub rules: &'a TileRules,
    pub diff: Difficulty,
    pub params: &'a GenParams,
    pub plan: &'a Plan,
    pub spawn: Body,
    pub level_key: &'a str,
    pub window_ticks: i64,
    pub band_top: i64,
    pub min_flight: i64,
    pub fallbacks: Vec<usize>,
    pub dropped: Vec<usize>,
    solve_cache: std::collections::HashMap<(i64, i64, i64), Option<mpe_physics::BeatJump>>,
    land_cache: std::collections::HashMap<(u32, i64), Option<u32>>,
    tol_cache: std::collections::HashMap<(i64, i64, i64, u32, i64), Option<mpe_physics::BeatJump>>,
    /// Rejected candidates by reason, for tuning.
    pub rejects: std::collections::BTreeMap<&'static str, u32>,
}

/// Inputs of one sweep run.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub off: i64,
    pub hold: u32,
}

/// Result of a run from the takeoff snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    Landed { tick: i64, ty: i64, x: i64 },
    Died,
    NoTakeoff,
    Timeout,
}

/// Simulate from `b` at tick `from` to tick `to` (exclusive end), holding right, jump held on
/// `[ps, pe)`.
pub fn sim<W: Tiles>(p: &PhysicsProfile, w: &W, mut b: Body, from: i64, to: i64, press: (i64, i64)) -> Body {
    for k in from..to {
        let jump = k >= press.0 && k < press.1;
        step(&mut b, p, w, Input::right(jump));
    }
    b
}

/// Ticks after the release of a press within which a jump from `b` has landed or fallen past the
/// kill plane of `w`: at most the longest rise, slowed each tick by the smaller of `gravity_up`
/// (held) and `gravity_release` (let go), then a fall from no higher than the rising speed per
/// rising tick above `b` to the kill plane, at `max_fall` once `gravity_down` has reached it. An
/// upper bound, so slow-falling profiles, and ones whose release gravity is the weaker, are
/// checked through their real landing (SPEC-NOTES 34q, 34s).
pub fn flight_bound<W: Tiles>(p: &PhysicsProfile, w: &W, b: &Body) -> i64 {
    let v = (p.jump_velocity as i128).max(b.vy as i128).max(0);
    let g = (p.gravity_up.min(p.gravity_release) as i128).max(1);
    let rise = (v + g - 1) / g;
    let gd = (p.gravity_down as i128).max(1);
    let m = (p.max_fall as i128).max(1);
    let fall = v * rise + (b.y as i128 - w.kill_y() as i128).max(0);
    let accel = (m + gd - 1) / gd;
    let t = rise + accel + (fall + m - 1) / m + 2;
    t.min(i64::MAX as i128 / 4) as i64
}

/// One run of the window sweep: from `b0` at `t0`, press at `t + off` for `hold` ticks, until the
/// first landing after a takeoff.
pub fn run_jump<W: Tiles>(p: &PhysicsProfile, w: &W, b0: Body, t0: i64, t: i64, pr: Probe) -> RunEnd {
    let mut b = b0;
    let ps = t + pr.off;
    let pe = ps + pr.hold as i64;
    let mut took_off = false;
    let end = (pe.max(t0) + 600).max(pe + flight_bound(p, w, &b0));
    let mut k = t0;
    while k < end {
        let jump = k >= ps && k < pe;
        step(&mut b, p, w, Input::right(jump));
        k += 1;
        if b.dead {
            return RunEnd::Died;
        }
        if k > ps && b.vy > 0 {
            took_off = true;
        }
        if took_off && b.grounded {
            return RunEnd::Landed { tick: k, ty: b.y.div_euclid(U), x: b.x };
        }
        if !took_off && k > ps + 2 * TICK_HZ {
            return RunEnd::NoTakeoff;
        }
    }
    RunEnd::Timeout
}

/// One run of the buffered-press check (C6, SPEC-NOTES 34o): from `pre`, the golden body at tick
/// `t_prev` of the previous action, that action pressed on `prev_press` (empty for a walk-off),
/// and this jump pressed at `t + off` for `hold` ticks, until this jump's first landing. A press
/// before the previous landing waits in the jump buffer and takes off on that landing with only
/// what is left of its hold. The previous press is let go a tick before this one, as a player
/// must for the second press to count.
pub fn run_chain<W: Tiles>(
    p: &PhysicsProfile,
    w: &W,
    pre: Body,
    t_prev: i64,
    prev_press: (i64, i64),
    t: i64,
    pr: Probe,
) -> RunEnd {
    let mut b = pre;
    let ps = t + pr.off;
    let pe = ps + pr.hold as i64;
    let q = (prev_press.0, prev_press.1.min(ps - 1));
    // 0: before the previous action leaves the ground, 1: in its flight, 2: back down, 3: this
    // jump in the air.
    let mut phase = 0;
    let end = (pe.max(t_prev) + 1200).max(pe + flight_bound(p, w, &pre));
    let mut k = t_prev;
    while k < end {
        let jump = (k >= q.0 && k < q.1) || (k >= ps && k < pe);
        step(&mut b, p, w, Input::right(jump));
        k += 1;
        if b.dead {
            return RunEnd::Died;
        }
        phase = match phase {
            0 if !b.grounded => 1,
            1 if b.grounded => 2,
            2 if k > ps && b.vy > 0 => 3,
            3 if b.grounded => return RunEnd::Landed { tick: k, ty: b.y.div_euclid(U), x: b.x },
            ph => ph,
        };
        if phase < 3 && k > ps + 2 * TICK_HZ {
            return RunEnd::NoTakeoff;
        }
    }
    RunEnd::Timeout
}

/// The presses the buffered-press check runs (SPEC-NOTES 34o): the earliest press and the latest
/// one still before the previous action's latest landing `lp`, each with the shortest and the
/// longest hold sequencing counts on. Every buffered press takes off on the same landing, so the
/// earliest press with the shortest hold keeps the least of its hold and the latest press with
/// the longest hold the most.
pub fn chain_probes(early: i64, late: i64, t: i64, lp: i64, hold_min: u32, hold_seq: u32) -> Vec<Probe> {
    let last = (lp - 1 - t).min(late);
    let mut v: Vec<Probe> = Vec::new();
    if last < -early {
        return v;
    }
    for (off, hold) in [(-early, hold_min), (-early, hold_seq), (last, hold_min), (last, hold_seq)] {
        if !v.iter().any(|q| q.off == off && q.hold == hold) {
            v.push(Probe { off, hold });
        }
    }
    v
}

/// The previous action's press for `run_chain`: a jump's latest-landing press, at the end of its
/// late window held to `hold_seq`; none for a walk-off.
pub fn prev_press(a: &Act) -> (i64, i64) {
    match a.kind {
        Kind::Jump => (a.t + a.late, a.t + a.late + a.hold_seq as i64),
        Kind::Drop => (0, 0),
    }
}

/// Probes of the window sweep (10 sec 8.2), extremes first so a failing candidate stops early.
/// `hold_seq` (the top of the sequencing band, C6) is probed at the edges too, so the latest
/// landing within that band is measured, not only the one at `hold` (SPEC-NOTES 34f).
pub fn probes(early: i64, late: i64, hold: u32, hold_min: u32, hold_seq: u32, full: u32) -> Vec<Probe> {
    let mut v: Vec<Probe> = Vec::with_capacity((early + late + 10) as usize);
    let push = |off: i64, h: u32, v: &mut Vec<Probe>| {
        let pr = Probe { off, hold: h };
        if !v.iter().any(|q| q.off == off && q.hold == h) {
            v.push(pr);
        }
    };
    for (off, h) in [(-early, hold_min), (late, full), (-early, full), (late, hold_min), (0, hold_min), (0, full)] {
        push(off, h, &mut v);
    }
    for off in [-early, late, 0] {
        push(off, hold, &mut v);
    }
    for off in [late, -early, 0] {
        push(off, hold_seq, &mut v);
    }
    for off in -early..=late {
        push(off, hold, &mut v);
    }
    v
}

fn ceil_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b) + i64::from(a.rem_euclid(b) != 0)
}

impl<'a> Geo<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        p: &'a PhysicsProfile,
        rules: &'a TileRules,
        diff: Difficulty,
        params: &'a GenParams,
        plan: &'a Plan,
        level_key: &'a str,
        min_flight: i64,
        spawn_x: i64,
    ) -> Geo<'a> {
        // An imported value is bounded before it becomes ticks (SPEC-NOTES 34r).
        let window_ms = params.forgiveness_ms.map_or(diff.window_ms, |f| f.clamp(0, crate::MAX_FORGIVENESS_MS));
        let body_tiles = ceil_div(p.hitbox_h as i64, U);
        Geo {
            p,
            table: JumpTable::new(p, rules.max_drop_tiles),
            runner: Runner::new(p, plan.start_tick, spawn_x),
            rules,
            diff,
            params,
            plan,
            spawn: Body::new(spawn_x, FLOOR_TY * U, true),
            level_key,
            window_ticks: round_div64(window_ms * TICK_HZ, 1000),
            band_top: FLOOR_TY + rules.band_tiles - body_tiles - 2,
            min_flight,
            fallbacks: Vec::new(),
            dropped: Vec::new(),
            rejects: Default::default(),
            solve_cache: Default::default(),
            land_cache: Default::default(),
            tol_cache: Default::default(),
        }
    }

    fn solve(&mut self, flight: i64, lo: i64, hi: i64) -> Option<mpe_physics::BeatJump> {
        if let Some(r) = self.solve_cache.get(&(flight, lo, hi)) {
            return *r;
        }
        let r = solve_with_table(&mut self.table, flight.max(0) as u32, lo, Some(hi));
        self.solve_cache.insert((flight, lo, hi), r);
        r
    }

    fn landing(&mut self, h: u32, dy: i64) -> Option<u32> {
        if let Some(r) = self.land_cache.get(&(h, dy)) {
            return *r;
        }
        let r = self.table.landing(h, dy);
        self.land_cache.insert((h, dy), r);
        r
    }

    fn x(&self, t: i64) -> i64 {
        self.runner.x(t)
    }

    fn w(&self) -> i64 {
        self.p.hitbox_w as i64
    }

    fn lethal(&self, section_intensity: i64) -> bool {
        match self.params.lethal_pits {
            Pits::Never => false,
            Pits::Always => true,
            Pits::Auto => match self.diff.pits {
                PitRule::Never => false,
                PitRule::WhenIntense => section_intensity >= 500,
                PitRule::Always => true,
            },
        }
    }

    /// Golden body at tick `to`, following the last placed action.
    fn golden_to<W: Tiles>(&self, w: &W, st: &State, to: i64) -> Body {
        match st.acts.last() {
            Some(a) => {
                let press = if a.kind == Kind::Jump { (a.t, a.t + a.hold as i64) } else { (0, 0) };
                sim(self.p, w, a.pre, a.t, to, press)
            }
            None => sim(self.p, w, self.spawn, self.plan.start_tick, to, (0, 0)),
        }
    }

    fn dy_range(&self, verb: Verb, class: Class, flat: bool) -> (i64, i64) {
        let big = 1 << 20;
        let v = if flat {
            (0, 0)
        } else {
            match verb {
                Verb::Gap | Verb::AirJump => (-2, 2),
                Verb::Rise => (1, big),
                Verb::FallGap | Verb::Drop => (-big, -1),
                Verb::HopHazard => (0, 0),
            }
        };
        let c = match class {
            Class::Up => (1, big),
            Class::Flat => (0, 0),
            Class::Down => (-big, -1),
        };
        let (lo, hi) = (v.0.max(c.0), v.1.min(c.1));
        if lo <= hi {
            (lo, hi)
        } else {
            v
        }
    }

    /// Try one candidate for action `pa`. On success returns the action, the new committed
    /// columns and the new standing row.
    fn try_cand(&mut self, st: &State, i: usize, c: Cand, bans: &BTreeSet<Ban>) -> Option<(Act, Vec<Col>, i64)> {
        let plan = self.plan;
        let pa: Planned = plan.actions[i];
        let t = pa.p.tick;
        // The goal acts as one more action, so the last landing comes before it.
        let tn = plan.actions.get(i + 1).map(|q| q.p.tick).unwrap_or(plan.end_tick - TICK_HZ / 4);
        let free = pa.p.free;
        let pmin =
            if free { self.rules.platform_min_tiles.max(FREE_PLATFORM_MIN) } else { self.rules.platform_min_tiles };
        let prev = st.acts.last();
        let prev_a = prev.map(|a| a.a).unwrap_or(0);
        let ty = st.ty;
        let w = self.w();
        let mut min_e = prev_a + pmin - 1;
        if let Some(a) = prev {
            min_e = min_e.max(col(self.x(a.lreach) + w - 1));
        }
        min_e = min_e.max(st.cols.len() as i64 - 1);

        if c.verb == Verb::Drop && !c.flat {
            if free || pa.p.sal >= 500 {
                return self.rej("drop_not_allowed");
            }
            let dy = if c.class == Class::Down { -2 } else { -1 };
            // C2: the tile rules cap a walk-off descent as they cap a jump's.
            let dy = dy.max(FLOOR_TY - ty).max(-self.rules.max_drop_tiles);
            if dy > -1 || bans.contains(&(i, Verb::Drop, dy)) {
                return self.rej("drop_no_room");
            }
            let e = col(self.x(t)) - 1;
            if e < min_e {
                return self.rej("drop_edge");
            }
            let mut extra: Vec<Col> = (st.cols.len() as i64..=e).map(|_| Col::ground(ty)).collect();
            let a = e + 1;
            let land_ty = ty + dy;
            extra.push(Col::ground(land_ty));
            let world = HeightWorld { cols: &st.cols, extra: &extra, tail_top: land_ty };
            let pre = self.golden_to(&world, st, t);
            // Walk on from the previous landing until the first landing on the lower row.
            let k0 = prev.map(|a| a.lplus.max(a.t)).unwrap_or(plan.start_tick).min(t);
            let mut b = self.golden_to(&world, st, k0);
            let mut k = k0;
            let mut land = None;
            while k < t + 4 * TICK_HZ {
                step(&mut b, self.p, &world, Input::right(false));
                k += 1;
                if b.dead {
                    return self.rej("other");
                }
                if b.grounded && b.y.div_euclid(U) != ty {
                    land = Some((k, b.y.div_euclid(U)));
                    break;
                }
            }
            let Some((lt, lty)) = land else { return self.rej("drop_no_landing") };
            if lty != land_ty || lt > tn {
                return self.rej("other");
            }
            extra.pop();
            let act = Act {
                idx: i,
                t,
                verb: Verb::Drop,
                flat: false,
                class: c.class,
                kind: Kind::Drop,
                dy,
                hold: 0,
                land_tick: lt,
                land_ty,
                takeoff_x: pre.x,
                early: 0,
                late: 0,
                pre,
                a,
                lplus: lt,
                lreach: lt,
                pit: None,
                hold_min: 0,
                hold_seq: 0,
            };
            return Some((act, extra, land_ty));
        }

        // Jump verbs.
        let (mut lo, mut hi) = self.dy_range(c.verb, c.class, c.flat);
        let cap = self.rules.max_rise_tiles.min(self.diff.max_rise.unwrap_or(i64::MAX));
        hi = hi.min(cap).min(self.band_top - ty);
        lo = lo.max(-self.rules.max_drop_tiles).max(FLOOR_TY - ty);
        if lo > hi {
            return self.rej("dy_range_empty");
        }
        let full = self.table.full_hold;
        let two_beats = 2 * self.beat_ticks_at(pa);
        let limit = if pa.group_end { (t + two_beats).min(tn) } else { tn };
        let max_flight = self.landing(full, lo).map(|v| v as i64).unwrap_or(0);
        let targets: Vec<i64> = if free {
            vec![limit]
        } else {
            let hi_idx = plan.grid_ticks.partition_point(|&g| g <= limit);
            plan.grid_ticks[..hi_idx]
                .iter()
                .rev()
                .copied()
                .filter(|&g| g - t >= self.min_flight && g - t <= max_flight)
                .take(4)
                .collect()
        };
        let mut chosen = None;
        for &tau in &targets {
            let Some(bj) = self.solve(tau - t, lo, hi) else { continue };
            if chosen.is_none() {
                chosen = Some(bj);
            }
            if (bj.land_ticks as i64 - (tau - t)).abs() <= LAND_SLACK {
                chosen = Some(bj);
                break;
            }
        }
        if targets.is_empty() {
            // No grid tick fits: aim for the shortest legal flight.
            chosen = self.solve(self.min_flight, lo, hi);
        }
        let Some(first) = chosen else { return self.rej("no_solve") };
        if let Some(r) = self.check_jump(st, i, c, bans, first) {
            return Some(r);
        }
        // The first choice failed its windows (10 sec 5.3, 5.4). Try jumps whose whole hold band
        // reaches the landing row, first at the grid targets, then off the grid at the longest
        // flight before the next action: an off-grid landing is accepted (10 sec 5.3), and a
        // longer flight leaves room for a gap between the windows (SPEC-NOTES 34m).
        if free {
            return None;
        }
        let tol = self.diff.hold_tol as u32;
        let mut alts: Vec<i64> = targets.iter().map(|&g| g - t).collect();
        alts.push(limit - t);
        let mut tried = vec![first];
        // Where the previous action may land after `t`, a press on the beat waits in the buffer
        // and takes off on that landing (SPEC-NOTES 34o): try the same landings again with the
        // shorter flight from there.
        let wait = st.acts.last().map_or(0, |a| (a.lplus - t).max(0));
        let mut tries: Vec<(i64, i64)> = alts.iter().map(|&f| (f, tn - t)).collect();
        if wait > 0 {
            tries.extend(alts.iter().map(|&f| (f - wait, tn - t - wait)));
        }
        for (f, cap) in tries {
            let Some(bj) = self.solve_tol(f, lo, hi, tol, cap) else { continue };
            if tried.contains(&bj) {
                continue;
            }
            tried.push(bj);
            if let Some(r) = self.check_jump(st, i, c, bans, bj) {
                return Some(r);
            }
        }
        None
    }

    /// A beat-locked jump whose holds `hold - tol ..= full` all reach the landing row and that
    /// lands no later than `cap` ticks after takeoff (the next action, C6), with the objective
    /// and tie order of `solve_beat_jump` (10 sec 5.3).
    fn solve_tol(&mut self, flight: i64, lo: i64, hi: i64, tol: u32, cap: i64) -> Option<mpe_physics::BeatJump> {
        let key = (flight, lo, hi, tol, cap);
        if let Some(r) = self.tol_cache.get(&key) {
            return *r;
        }
        let target = flight.max(0) as u32;
        let mut best: Option<((u32, i64, i64, i64), mpe_physics::BeatJump)> = None;
        for hold in 1..=self.table.full_hold {
            let low = hold.saturating_sub(tol).max(1);
            for dy in lo..=hi {
                let Some(land) = self.landing(hold, dy) else { break };
                if self.landing(low, dy).is_none() {
                    break;
                }
                if land as i64 > cap {
                    continue;
                }
                let k = (land.abs_diff(target), -(hold as i64), dy.abs(), -dy);
                if best.as_ref().is_none_or(|(b, _)| k < *b) {
                    best = Some((k, mpe_physics::BeatJump { hold, dy_tiles: dy, land_ticks: land }));
                }
            }
        }
        let r = best.map(|b| b.1);
        self.tol_cache.insert(key, r);
        r
    }

    /// Check one jump for action `i` against C1–C7 by the window sweep, and lay its columns.
    fn check_jump(
        &mut self,
        st: &State,
        i: usize,
        c: Cand,
        bans: &BTreeSet<Ban>,
        bj: mpe_physics::BeatJump,
    ) -> Option<(Act, Vec<Col>, i64)> {
        let plan = self.plan;
        let pa: Planned = plan.actions[i];
        let t = pa.p.tick;
        let tn = plan.actions.get(i + 1).map(|q| q.p.tick).unwrap_or(plan.end_tick - TICK_HZ / 4);
        let free = pa.p.free;
        let wt = if free { round_div64(FREE_WINDOW_MS * TICK_HZ, 1000) } else { self.window_ticks };
        let pmin =
            if free { self.rules.platform_min_tiles.max(FREE_PLATFORM_MIN) } else { self.rules.platform_min_tiles };
        let prev = st.acts.last();
        let prev_a = prev.map(|a| a.a).unwrap_or(0);
        let ty = st.ty;
        let w = self.w();
        let buffer = self.p.jump_buffer_ticks as i64;
        let mut min_e = prev_a + pmin - 1;
        if let Some(a) = prev {
            min_e = min_e.max(col(self.x(a.lreach) + w - 1));
        }
        min_e = min_e.max(st.cols.len() as i64 - 1);
        let sec = &plan.sections[pa.section];
        let lethal = self.lethal(sec.intensity);
        let full = self.table.full_hold;
        let dy = bj.dy_tiles;
        let verb = if c.flat { Verb::Gap } else { c.verb };
        if bans.contains(&(i, verb, dy)) && !c.flat {
            return self.rej("other");
        }
        let hold = bj.hold;
        let hold_min = hold.saturating_sub(self.diff.hold_tol as u32).max(1);
        // Sequencing uses the holds a player can be expected to give, `h ± hold_tol`; the full
        // hold is still swept for safety (see docs/SPEC-NOTES.md).
        let hold_seq = (hold + self.diff.hold_tol as u32).min(full);
        let (mut minland, mut maxland) = (i64::MAX, i64::MIN);
        for h in hold_min..=full {
            let Some(l) = self.landing(h, dy) else { return self.rej("hold_cannot_reach") };
            let l = l as i64;
            minland = minland.min(l);
            if h <= hold_seq {
                maxland = maxland.max(l);
            }
        }
        // C6: a late press held to `hold_seq` must land within the jump buffer of the next
        // action's on-beat press, or that press expires in the air (SPEC-NOTES 34f).
        let late = wt.min(tn + buffer - t - maxland);
        if late < 0 {
            return self.rej("late_window_negative");
        }
        let early = match prev {
            Some(a) => wt.min(t - a.lplus + buffer),
            None => wt,
        }
        .max(0)
        .min(t - plan.start_tick);
        // A press before the previous action's latest landing waits in the jump buffer and takes
        // off on that landing with what is left of its hold (SPEC-NOTES 34o): the earliest
        // landing may then come sooner.
        if let Some(a) = prev.filter(|a| a.lplus > t - early) {
            let left = (hold_min as i64 - (a.lplus - (t - early))).max(1) as u32;
            if let Some(l) = self.landing(left, dy) {
                minland = minland.min(a.lplus - (t - early) + l as i64);
            }
        }
        let lminus = t - early + minland;
        let land_ty = ty + dy;
        let x_late = self.x(t + late);
        let x_lm = self.x(lminus);
        // Takeoff end `e` and landing start `a` per verb.
        let (e, a, gap_kind) = if c.flat {
            (min_e.max(col(x_late)), prev_a, 0u8)
        } else {
            match c.verb {
                Verb::Gap | Verb::FallGap | Verb::AirJump => {
                    let e = min_e.max(col(x_late));
                    let opts = [col(x_lm), col(x_lm + w - 1)];
                    let a = opts[c.aopt as usize];
                    if c.aopt == 1 && opts[1] == opts[0] {
                        return self.rej("gap_same_option");
                    }
                    if a < e + 2 {
                        return self.rej("gap_too_short");
                    }
                    (e, a, 1)
                }
                Verb::HopHazard => {
                    let e = min_e.max(col(x_late + w - 1));
                    let a = col(x_lm);
                    if a < e + 2 {
                        return self.rej("hazard_too_short");
                    }
                    (e, a, 2)
                }
                Verb::Rise => {
                    let lo_a = (min_e + 1).max(col(x_late + w - 1) + 1);
                    let hi_a = col(x_lm + w - 1);
                    if lo_a > hi_a {
                        return self.rej("rise_no_room");
                    }
                    let opts = [hi_a, (lo_a + hi_a) / 2, lo_a];
                    let a = opts[c.aopt as usize];
                    if opts[..c.aopt as usize].contains(&a) {
                        return self.rej("rise_same_option");
                    }
                    (a - 1, a, 0)
                }
                Verb::Drop => unreachable!(),
            }
        };
        // Landing pads (10 sec 2.3, 4.2): no gap or hazard covers a section's first-beat column,
        // where its checkpoint stands (SPEC-NOTES 34g).
        if gap_kind != 0
            && self.plan.sections.iter().any(|s| {
                let c = self.runner.col(sample_to_tick(s.start_sample)).max(0);
                c > e && c < a
            })
        {
            return self.rej("checkpoint_pad");
        }
        let mut extra: Vec<Col> = Vec::new();
        let base = st.cols.len() as i64;
        let mut pit = None;
        if !c.flat {
            for _ in base..=e {
                extra.push(Col::ground(ty));
            }
            match gap_kind {
                1 => {
                    let floor = if lethal { None } else { Some(ty.min(land_ty) - 1) };
                    for _ in e + 1..a {
                        extra.push(Col { top: floor, hazard: false });
                    }
                    pit = Some((e + 1, a - 1, !lethal));
                }
                2 => {
                    for _ in e + 1..a {
                        extra.push(Col { top: Some(ty), hazard: true });
                    }
                }
                _ => {}
            }
        }
        let tail = if c.flat { ty } else { land_ty };
        let world = HeightWorld { cols: &st.cols, extra: &extra, tail_top: tail };
        let t0 = t - early;
        let b0 = self.golden_to(&world, st, t0);
        let mut lplus = i64::MIN;
        let mut lreach = i64::MIN;
        let mut golden_land = None;
        let need_x = if c.flat { i64::MIN } else { a * U };
        for pr in probes(early, late, hold, hold_min, hold_seq, full) {
            match run_jump(self.p, &world, b0, t0, t, pr) {
                RunEnd::Landed { tick, ty: lt, x } => {
                    if lt != land_ty || x + w - 1 < need_x {
                        return self.rej("wrong_landing");
                    }
                    lreach = lreach.max(tick);
                    if pr.hold <= hold_seq {
                        lplus = lplus.max(tick);
                    }
                    if pr.off == 0 && pr.hold == hold {
                        golden_land = Some(tick);
                    }
                }
                RunEnd::Died => return self.rej("died"),
                RunEnd::NoTakeoff => return self.rej("no_takeoff"),
                RunEnd::Timeout => return self.rej("timeout"),
            }
        }
        if let Some(pa) = prev.filter(|a| a.lplus > t - early) {
            for pr in chain_probes(early, late, t, pa.lplus, hold_min, hold_seq) {
                let why = match run_chain(self.p, &world, pa.pre, pa.t, prev_press(pa), t, pr) {
                    RunEnd::Landed { tick, ty: lt, x } if lt == land_ty && x + w > need_x => {
                        lreach = lreach.max(tick);
                        if pr.hold <= hold_seq {
                            lplus = lplus.max(tick);
                        }
                        continue;
                    }
                    RunEnd::Landed { .. } => "buffered_landing",
                    RunEnd::Died => "buffered_died",
                    RunEnd::NoTakeoff | RunEnd::Timeout => "buffered_no_takeoff",
                };
                return self.rej(why);
            }
        }
        let Some(land_tick) = golden_land else { return self.rej("no_golden") };
        if land_tick > tn || lplus > tn + buffer {
            return self.rej("sequencing");
        }
        let pre = sim(self.p, &world, b0, t0, t, (0, 0));
        let act = Act {
            idx: i,
            t,
            verb,
            flat: c.flat,
            class: c.class,
            kind: Kind::Jump,
            dy,
            hold,
            land_tick,
            land_ty,
            takeoff_x: pre.x,
            early,
            late,
            pre,
            a,
            lplus,
            lreach,
            pit,
            hold_min,
            hold_seq,
        };
        Some((act, extra, tail))
    }

    fn rej<T>(&mut self, why: &'static str) -> Option<T> {
        *self.rejects.entry(why).or_insert(0) += 1;
        None
    }

    fn beat_ticks_at(&self, pa: Planned) -> i64 {
        let bt = &self.plan.beat_ticks;
        let b = pa.p.beat;
        if b + 1 < bt.len() {
            bt[b + 1] - bt[b]
        } else if b >= 1 && b < bt.len() {
            bt[b] - bt[b - 1]
        } else {
            TICK_HZ / 2
        }
    }

    fn candidates(&self, pa: Planned, rng: &mut Pcg32) -> Vec<Cand> {
        let w = crate::plan::verb_weights(&self.diff, self.rules, self.p.air_jumps > 0);
        let aopts = |v: Verb| -> u8 {
            match v {
                Verb::Gap | Verb::FallGap => 2,
                Verb::Rise => 3,
                _ => 1,
            }
        };
        let mut first: Vec<Cand> =
            (0..aopts(pa.verb)).map(|k| Cand { verb: pa.verb, class: pa.class, aopt: k, flat: false }).collect();
        if pa.verb == Verb::AirJump {
            first.clear();
        }
        let mut rest = Vec::new();
        for (vi, &v) in Verb::ALL.iter().enumerate() {
            if w[vi] == 0 {
                continue;
            }
            for &cl in &Class::ALL {
                for k in 0..aopts(v) {
                    let c = Cand { verb: v, class: cl, aopt: k, flat: false };
                    if !first.contains(&c) {
                        rest.push(c);
                    }
                }
            }
        }
        rng.shuffle(&mut rest);
        first.extend(rest);
        // A jump on flat ground fits whenever the windows overlap too much for a gap.
        first.push(Cand { verb: Verb::Gap, class: Class::Flat, aopt: 0, flat: true });
        first
    }

    fn apply(st: &mut State, act: Act, extra: Vec<Col>, ty: i64) {
        st.cols.extend(extra);
        st.ty = ty;
        st.acts.push(act);
    }

    /// Place every action of one section (10 sec 5.5).
    pub fn solve_section(&mut self, st: &mut State, section: usize, bans: &BTreeSet<Ban>) {
        let idxs: Vec<usize> =
            (0..self.plan.actions.len()).filter(|&i| self.plan.actions[i].section == section).collect();
        let mut rng = Pcg32::from_seed(derive_seed(self.level_key, "gen/geometry", section as u32));
        struct Frame {
            cands: Vec<Cand>,
            next: usize,
            saved: (usize, i64, usize),
        }
        let mut stack: Vec<Frame> = Vec::new();
        let mut budget = SECTION_BUDGET;
        let mut k = 0;
        let mut fail_at = None;
        while k < idxs.len() {
            let i = idxs[k];
            if stack.len() == k {
                let cands = self.candidates(self.plan.actions[i], &mut rng);
                stack.push(Frame { cands, next: 0, saved: (st.cols.len(), st.ty, st.acts.len()) });
            }
            let (cl, cty, ca) = stack[k].saved;
            st.cols.truncate(cl);
            st.ty = cty;
            st.acts.truncate(ca);
            let mut placed = false;
            while stack[k].next < stack[k].cands.len() && budget > 0 {
                let c = stack[k].cands[stack[k].next];
                stack[k].next += 1;
                budget -= 1;
                if let Some((act, extra, ty)) = self.try_cand(st, i, c, bans) {
                    Self::apply(st, act, extra, ty);
                    placed = true;
                    break;
                }
            }
            if placed {
                k += 1;
                continue;
            }
            if budget == 0 || k == 0 {
                fail_at = Some(k);
                break;
            }
            stack.pop();
            k -= 1;
        }
        if fail_at.is_none() {
            // A section of jumps that are all on flat ground counts as a fallback too: the search
            // found no gap, rise or hazard that fits the windows (10 sec 5.5).
            let placed: Vec<&Act> = st.acts.iter().filter(|a| self.plan.actions[a.idx].section == section).collect();
            let judged = placed.iter().filter(|a| !self.plan.actions[a.idx].p.free).count();
            if judged >= 2 && placed.iter().all(|a| a.flat || self.plan.actions[a.idx].p.free) {
                self.fallbacks.push(section);
            }
        }
        if let Some(k0) = fail_at {
            // Fallback (10 sec 5.5): flat jumps from the first failing action on.
            let (cl, cty, ca) = stack[k0].saved;
            st.cols.truncate(cl);
            st.ty = cty;
            st.acts.truncate(ca);
            self.fallbacks.push(section);
            for &i in &idxs[k0..] {
                let c = Cand { verb: Verb::Gap, class: Class::Flat, aopt: 0, flat: true };
                match self.try_cand(st, i, c, bans) {
                    Some((act, extra, ty)) => Self::apply(st, act, extra, ty),
                    None => self.dropped.push(i),
                }
            }
        }
    }

    /// Place everything and finish with the goal and outro.
    pub fn build(&mut self, bans: &BTreeSet<Ban>) -> State {
        let mut st = State { cols: Vec::new(), ty: FLOOR_TY, acts: Vec::new() };
        for s in 0..self.plan.sections.len() {
            self.solve_section(&mut st, s, bans);
        }
        st
    }
}
