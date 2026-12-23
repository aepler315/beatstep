//! `mpe-gen`: the level generator (spec 10).

pub mod config;
pub mod geom;
pub mod plan;
pub mod selftest;
pub mod synth;
pub mod verify;
pub mod world;

pub use config::{difficulty, Difficulty, EndPolicy, GenParams, Pits, TileRules};

use geom::{Act, Ban, Geo, Kind, State};
use mpe_core::grid::HAZARD;
use mpe_core::time::sample_to_tick;
use mpe_core::{content_id, derive_seed, Diag, Diagnostics, Outcome, Pcg32, SR, TICK_HZ};
use mpe_physics::sim::col;
use mpe_physics::{JumpTable, PhysicsProfile, U};
use plan::{Plan, PlanInputs, Song};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use world::{to_grid, Col, FLOOR_TY, ORIGIN_TY};

/// The widest timing window a level may ask for, in ms. `forgiveness_ms` beyond it, or below 0,
/// is used as the nearest bound, so an imported value cannot overflow when it becomes ticks
/// (SPEC-NOTES 34r).
pub const MAX_FORGIVENESS_MS: i64 = 10_000;

pub const GEN_VERSION: &str = "mpe-gen/1.3.0";
/// Repair rounds after the first build (10 sec 8.4).
const MAX_REPAIRS: usize = 8;
const MAX_WIDTH: i64 = 1_000_000;
/// Longest song span in ticks: the ingest's 3-hour cap (05 sec 2.5) plus a minute. Per-tick
/// work (free-play points, verification traces) scales with it even when the grid is narrow.
const MAX_SPAN_TICKS: i64 = (3 * 3600 + 60) * TICK_HZ;
/// Spawn x in units.
pub const SPAWN_X: i64 = 2 * U;
/// Outro run after the goal, ticks (10 sec 2.3).
const OUTRO_TICKS: i64 = 3 * TICK_HZ;
/// Longest full jump the generator searches: 10 s of rising, eight times the recommended
/// physics' longest (09 sec 2.1). The solver, the reach graph and verification try holds up to
/// the full hold, so an accepted profile that rises for hours would never finish (SPEC-NOTES 34e).
pub const MAX_FULL_HOLD_TICKS: u32 = 10 * TICK_HZ as u32;

pub struct GenInput<'a> {
    /// Beat artifact with any analysis override already applied.
    pub beats: &'a Value,
    pub beats_id: &'a str,
    pub structure: &'a Value,
    pub structure_id: &'a str,
    pub override_id: Option<&'a str>,
    pub physics: &'a PhysicsProfile,
    pub physics_id: &'a str,
    pub rules: &'a TileRules,
    pub params: &'a GenParams,
    /// Run the reachability graph in verification (always on outside benchmarks).
    pub check_softlocks: bool,
    /// Live-version transfer from a studio level (10 sec 7).
    pub transfer: Option<&'a Transfer<'a>>,
}

/// A studio level to borrow from (10 sec 7): the version alignment with this song as A and
/// the studio song as B, and the studio level's plan and structure.
pub struct Transfer<'a> {
    pub alignment: &'a Value,
    pub alignment_id: &'a str,
    pub reference_level_key: &'a str,
    pub reference_plan: &'a Plan,
    pub reference_structure: &'a Value,
}

impl Transfer<'_> {
    /// Resolves the alignment and the studio plan to bars. Every studio bar a live bar is paired
    /// with is kept: at the 1:2 beat ratio a live bar spans two studio bars, at 2:1 half of one
    /// (08 sec 4.1; SPEC-NOTES 95b).
    pub fn resolve(&self, live_bars: usize) -> plan::TransferPlan {
        let starts = plan::bar_starts(self.reference_structure);
        let meters: Vec<usize> = self.reference_structure["bars"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["start_beat"].as_u64().is_some())
            .map(|b| b["meter"].as_u64().unwrap_or(4).max(1) as usize)
            .collect();
        let mut studio: Vec<Vec<usize>> = vec![Vec::new(); live_bars];
        // At 2:1 the k-th entry naming a studio bar is its k-th half (`bar_pairs` is in order).
        let mut half = vec![0usize; live_bars];
        let mut seen: std::collections::BTreeMap<usize, usize> = Default::default();
        let ratio = self.alignment["beat_ratio"].as_str().unwrap_or("1:1");
        if self.alignment["kind"] == "version" {
            for p in self.alignment["bar_pairs"].as_array().into_iter().flatten() {
                let (a, b) = (p[0].as_i64().unwrap_or(-1), p[1].as_i64().unwrap_or(-1));
                if b < 0 {
                    continue;
                }
                let k = seen.entry(b as usize).or_insert(0);
                let nth = *k;
                *k += 1;
                if a >= 0 && (a as usize) < live_bars {
                    let l = &mut studio[a as usize];
                    if l.is_empty() {
                        half[a as usize] = nth;
                    }
                    if !l.contains(&(b as usize)) {
                        l.push(b as usize);
                    }
                }
            }
        }
        let pair: Vec<Option<usize>> = studio.iter().map(|l| l.first().copied()).collect();
        // The studio beats a live bar covers, where it is not one whole studio bar.
        let span = studio
            .iter()
            .zip(&half)
            .map(|(l, &h)| {
                let at = |b: usize| Some((*starts.get(b)?, *meters.get(b)?));
                match (ratio, l.as_slice()) {
                    ("1:2", &[x, y]) if y == x + 1 => Some((at(x)?.0, at(x)?.1 + at(y)?.1)),
                    ("2:1", &[x]) => {
                        let (s0, n) = at(x)?;
                        let first = n.div_ceil(2);
                        match (n >= 2, h) {
                            (true, 0) => Some((s0, first)),
                            (true, 1) => Some((s0 + first, n - first)),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            })
            .collect();
        let mut studio_bar: std::collections::BTreeMap<usize, std::collections::BTreeMap<u32, _>> = Default::default();
        // What the studio level holds: a planned action that geometry replaced or dropped was
        // never in it (SPEC-NOTES 95d).
        let studio_actions = self.reference_plan.placed.as_deref().unwrap_or(&self.reference_plan.actions);
        for a in studio_actions {
            let at =
                plan::bar_of(&starts, a.p.beat).zip(plan::bar_slot(&a.p, &starts, &self.reference_plan.beat_ticks));
            if let Some((b, s)) = at {
                studio_bar.entry(b).or_default().entry(s).or_insert((a.verb, a.class));
            }
        }
        let studio_label = starts
            .iter()
            .map(|&sb| {
                self.reference_plan
                    .sections
                    .iter()
                    .find(|s| sb >= s.start_beat && sb < s.end_beat)
                    .map(|s| s.label_index)
                    .unwrap_or(u32::MAX)
            })
            .collect();
        plan::TransferPlan {
            pair,
            span,
            studio_bar,
            studio_label,
            studio_motifs: self.reference_plan.motifs.clone(),
            studio_starts: starts,
        }
    }
}

pub struct GenOutput {
    pub level: Value,
    pub report: Value,
    pub plan: Plan,
}

/// `(plan_key, level_key)` (01 sec 3). Physics and tile rules shape the plan (10 sec 3.3, 3.5), so
/// `plan_key` also carries each part of the plan's `Shape` that they moved away from
/// `Shape::unbound`: `min_spacing` when `min_flight + 2` binds `Δmin`, `verb_weights` when the
/// rules (or physics) removed a verb. Where neither binds the key is the 01 sec 3 formula, so
/// those plans stay shared across physics and rules (SPEC-NOTES 34b).
pub fn keys(inp: &GenInput) -> (String, String) {
    let ov = inp.override_id.map(|s| json!(s)).unwrap_or(Value::Null);
    let params = inp.params.to_json();
    let shape = plan_shape(inp);
    let unbound = plan::Shape::unbound(&difficulty(inp.params.difficulty));
    let mut pk = json!({
        "beats": inp.beats_id, "structure": inp.structure_id, "override": ov,
        "gen": GEN_VERSION, "params": params,
    });
    if shape.min_spacing != unbound.min_spacing {
        pk["min_spacing"] = json!(shape.min_spacing);
    }
    if shape.weights != unbound.weights {
        pk["verb_weights"] = json!(shape.weights);
    }
    // A settle time inside every section's pad and the intro run moves no action.
    if shape.settle_ticks > plan::settle_free_ticks(&Song::from_beats(inp.beats), inp.structure) {
        pk["settle_ticks"] = json!(shape.settle_ticks);
    }
    let mut lk = json!({
        "beats": inp.beats_id, "structure": inp.structure_id, "override": ov,
        "physics": inp.physics_id, "rules": inp.rules.id(), "gen": GEN_VERSION, "params": params,
    });
    // A transfer changes the plan too, so both keys take it (SPEC-NOTES; 10 sec 7 names level_key).
    if let Some(t) = inp.transfer {
        for k in [&mut pk, &mut lk] {
            k["alignment"] = json!(t.alignment_id);
            k["reference_level"] = json!(t.reference_level_key);
        }
    }
    let plan_key = content_id(&pk).unwrap_or_default();
    let level_key = content_id(&lk).unwrap_or_default();
    (plan_key, level_key)
}

/// Landing tick of the 1-tick-hold jump at Δy = 0.
pub fn min_flight(p: &PhysicsProfile) -> i64 {
    JumpTable::new(p, 8).landing(1, 0).map(|v| v as i64).unwrap_or(TICK_HZ / 4)
}

/// The part of the plan that physics and tile rules decide (10 sec 3.3, 3.5). `keys` and
/// `make_plan` both read it from here, so the key covers everything the plan takes from them.
pub fn plan_shape(inp: &GenInput) -> plan::Shape {
    let diff = difficulty(inp.params.difficulty);
    let settle = world::Runner::new(inp.physics, 0, SPAWN_X).settle_ticks();
    plan::Shape::new(&diff, inp.rules, min_flight(inp.physics), inp.physics.air_jumps > 0, settle)
}

/// Build the musical plan only (used by GEN-03 and the CLI).
pub fn make_plan(inp: &GenInput, plan_key: &str) -> Plan {
    let song = Song::from_beats(inp.beats);
    let diff = difficulty(inp.params.difficulty);
    let tp = inp.transfer.map(|t| t.resolve(plan::bar_starts(inp.structure).len()));
    plan::plan(&PlanInputs {
        song: &song,
        structure: inp.structure,
        diff,
        plan_key,
        shape: plan_shape(inp),
        transfer: tp.as_ref(),
    })
}

struct Built {
    st: State,
    goal: (i64, i64),
    fallbacks: Vec<usize>,
    dropped: Vec<usize>,
}

fn build(inp: &GenInput, plan: &Plan, level_key: &str, bans: &BTreeSet<Ban>) -> Built {
    let diff = difficulty(inp.params.difficulty);
    let mf = min_flight(inp.physics);
    let mut geo = Geo::new(inp.physics, inp.rules, diff, inp.params, plan, level_key, mf, SPAWN_X);
    let mut st = geo.build(bans);
    let goal_tx = geo.runner.col(plan.end_tick).max(1);
    let outro_end = outro_end(&geo.runner, plan.end_tick);
    let ty = st.ty;
    while (st.cols.len() as i64) <= outro_end.max(goal_tx + 1) {
        st.cols.push(Col::ground(ty));
    }
    let goal_ty = st.cols[goal_tx as usize].top.unwrap_or(ty);
    Built { st, goal: (goal_tx, goal_ty), fallbacks: geo.fallbacks, dropped: geo.dropped }
}

/// Last column of the outro run (10 sec 2.3); `build` lays ground up to it.
fn outro_end(runner: &world::Runner, end_tick: i64) -> i64 {
    runner.col(end_tick + OUTRO_TICKS) + 2
}

/// `GEN_TOO_LONG` before anything is allocated per tick or per column: the song span, then the
/// projected grid width (the heightmap ends with the outro run, past every action).
fn too_long(inp: &GenInput) -> Option<Diag> {
    let song = Song::from_beats(inp.beats);
    let (start_tick, end_tick) = plan::span(&song);
    let first = song.ticks.first().copied().unwrap_or(start_tick).min(start_tick);
    let ticks = end_tick.saturating_sub(first);
    if ticks > MAX_SPAN_TICKS {
        return Some(Diag::error("GEN_TOO_LONG", format!("song spans {ticks} ticks (limit {MAX_SPAN_TICKS})")));
    }
    let runner = world::Runner::new(inp.physics, start_tick, SPAWN_X);
    let width = outro_end(&runner, end_tick) + 1;
    if width > MAX_WIDTH {
        return Some(Diag::error("GEN_TOO_LONG", format!("level would be {width} columns wide")));
    }
    // Skinning and play refuse bigger grids (SPEC-NOTES 34h).
    let cells = width as u64 * grid_height(inp.rules) as u64;
    if cells > mpe_core::grid::MAX_LEVEL_CELLS {
        return Some(Diag::error(
            "GEN_TOO_LONG",
            format!("level would have {cells} cells (limit {})", mpe_core::grid::MAX_LEVEL_CELLS),
        ));
    }
    None
}

fn grid_height(rules: &TileRules) -> i64 {
    rules.band_tiles + 12
}

/// Raise one column in the middle of each trench that holds a softlocked segment (10 sec 6.3).
fn add_steps(cols: &mut [Col], acts: &[Act], segs: &[mpe_physics::reach::Segment]) -> bool {
    let mut changed = false;
    for s in segs {
        for a in acts {
            if let Some((c0, c1, true)) = a.pit {
                if s.c0 <= c1 && s.c1 >= c0 {
                    let m = ((c0 + c1) / 2) as usize;
                    if let Some(top) = cols[m].top {
                        if top < a.land_ty.min(a.land_ty - a.dy) {
                            cols[m].top = Some(top + 1);
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    changed
}

/// Generate a level and its verification report (10 sec 11). The beat artifact must already
/// carry any override.
pub fn generate(inp: &GenInput) -> Outcome<GenOutput> {
    let mut diags: Diagnostics = Vec::new();
    if inp.params.rhythm_hazards {
        diags
            .push(Diag::warning("GEN_UNSUPPORTED_PARAM", "rhythm_hazards is reserved for a later version and ignored"));
    }
    if let Some(f) = inp.params.forgiveness_ms {
        if !(0..=MAX_FORGIVENESS_MS).contains(&f) {
            diags.push(Diag::warning(
                "GEN_PARAM_UNUSUAL",
                format!("forgiveness_ms {f} is outside 0 to {MAX_FORGIVENESS_MS}; the nearest of those is used"),
            ));
        } else if !(40..=400).contains(&f) {
            diags
                .push(Diag::warning("GEN_PARAM_UNUSUAL", format!("forgiveness_ms {f} is outside the usual 40 to 400")));
        }
    }
    if let Some(d) = too_long(inp) {
        diags.push(d);
        return Outcome::fail(diags);
    }
    let full = mpe_physics::full_hold_ticks(inp.physics);
    if full > MAX_FULL_HOLD_TICKS {
        diags.push(Diag::error(
            "GEN_PHYSICS_LIMIT",
            format!(
                "a full jump rises for {full} ticks (limit {MAX_FULL_HOLD_TICKS}, 10 s); lower jump_height_tiles or raise gravity_up_tps2"
            ),
        ));
        return Outcome::fail(diags);
    }
    let (plan_key, level_key) = keys(inp);
    let plan = make_plan(inp, &plan_key);
    if let Some((moved, aligned)) = plan.transferred {
        let share = (moved * 1000).checked_div(aligned).unwrap_or(0);
        diags.push(Diag::info(
            "GEN_TRANSFER_RATE",
            format!(
                "{moved} of {aligned} actions in aligned bars ({}.{}%) copy the studio level; {} actions in all.",
                share / 10,
                share % 10,
                plan.actions.len()
            ),
        ));
    }
    let p = inp.physics;
    let height = grid_height(inp.rules);
    let mut bans: BTreeSet<Ban> = BTreeSet::new();
    let mut round = 0;
    let (built, grid, ver) = loop {
        let mut b = build(inp, &plan, &level_key, &bans);
        if b.st.cols.len() as i64 > MAX_WIDTH {
            diags.push(Diag::error("GEN_TOO_LONG", format!("level would be {} columns wide", b.st.cols.len())));
            return Outcome::fail(diags);
        }
        let run = |b: &Built| {
            let grid = to_grid(&b.st.cols, height);
            let ver = verify::verify(&verify::VerifyInput {
                p,
                grid: &grid,
                acts: &b.st.acts,
                spawn: mpe_physics::Body::new(SPAWN_X, FLOOR_TY * U, true),
                start_tick: plan.start_tick,
                goal: b.goal,
                end_tick: plan.end_tick,
                full_hold: full,
                softlocks: inp.check_softlocks,
            });
            (grid, ver)
        };
        let (mut grid, mut ver) = run(&b);
        if !ver.softlocks.is_empty() && add_steps(&mut b.st.cols, &b.st.acts, &ver.softlocks) {
            (grid, ver) = run(&b);
        }
        if ver.passed || round >= MAX_REPAIRS {
            break (b, grid, ver);
        }
        let before = bans.len();
        for f in &ver.failures {
            if let Some(ai) = f.action {
                let a = &b.st.acts[ai];
                if !a.flat {
                    bans.insert((a.idx, a.verb, a.dy));
                }
            }
        }
        if bans.len() == before {
            break (b, grid, ver);
        }
        round += 1;
    };
    let mut fb: Vec<usize> = built.fallbacks.clone();
    fb.sort();
    fb.dedup();
    for s in &fb {
        diags.push(
            Diag::warning("GEN_FALLBACK", format!("section {s} fell back to flat jumps")).at(format!("sections/{s}")),
        );
    }
    let flat = built.st.acts.iter().filter(|a| a.flat).count();
    if flat > 0 {
        diags.push(Diag::info(
            "GEN_FLAT_JUMPS",
            format!("{flat} of {} actions are jumps on flat ground (no gap fits the windows)", built.st.acts.len()),
        ));
    }
    if !built.dropped.is_empty() {
        diags.push(Diag::warning(
            "GEN_FALLBACK",
            format!("{} planned actions had no room for a jump and were left out", built.dropped.len()),
        ));
    }
    if !ver.passed {
        let idx: Vec<String> = ver.failures.iter().filter_map(|f| f.action.map(|a| a.to_string())).collect();
        diags.push(Diag::warning(
            "GEN_UNVERIFIED",
            format!("verification failed ({}); failing actions: [{}]", ver.failures[0].detail, idx.join(", ")),
        ));
    }
    let song = Song::from_beats(inp.beats);
    let st = &built.st;
    let runner = world::Runner::new(p, plan.start_tick, SPAWN_X);
    // Actions.
    let actions: Vec<Value> = st
        .acts
        .iter()
        .map(|a| {
            let pa = plan.actions[a.idx];
            let mut o = json!({
                "beat_index": pa.p.beat,
                "tick": a.t,
                "kind": if a.kind == Kind::Jump { "jump" } else { "drop" },
                "hold_ticks": a.hold,
                "takeoff_x": a.takeoff_x,
                "land_tick": a.land_tick,
                "land_ty": a.land_ty,
                "window_early_ticks": a.early,
                "window_late_ticks": a.late,
                "land_latest_tick": a.lplus,
                "section": pa.section,
                "motif_slot": pa.p.slot,
                "verb": if a.flat { "flat" } else { a.verb.name() },
                "dy": a.dy,
            });
            if !pa.p.free && pa.p.sub > 0 {
                o["subdivision"] = json!(pa.p.sub);
            }
            o
        })
        .collect();
    // Zones and checkpoints (10 sec 4.1, 4.2).
    let width = st.cols.len() as i64;
    let mut zones = Vec::new();
    let mut checkpoints = Vec::new();
    for (i, s) in plan.sections.iter().enumerate() {
        let tx0 = if i == 0 { 0 } else { runner.col(sample_to_tick(s.start_sample)).clamp(0, width) };
        let tx1 = match plan.sections.get(i + 1) {
            Some(n) => runner.col(sample_to_tick(n.start_sample)).clamp(0, width),
            None => width,
        };
        let tx1 = tx1.max(tx0);
        // A free region inside a judged section gets zones of its own flagged `free_play`, with the
        // section's metadata (10 sec 4.4, 12 sec 3; SPEC-NOTES 34c).
        let mut free_cols: Vec<(i64, i64)> = Vec::new();
        if !s.free_play {
            for &(a, b) in &song.free_regions {
                let (a, b) = (a.max(s.start_sample), b.min(s.end_sample));
                if b <= a {
                    continue;
                }
                let ca = if a == s.start_sample { tx0 } else { runner.col(sample_to_tick(a)).clamp(tx0, tx1) };
                let cb = if b == s.end_sample { tx1 } else { runner.col(sample_to_tick(b)).clamp(tx0, tx1) };
                match free_cols.last_mut() {
                    Some(last) if ca <= last.1 => last.1 = last.1.max(cb),
                    _ if cb > ca => free_cols.push((ca, cb)),
                    _ => {}
                }
            }
        }
        let zone = |a: i64, b: i64, free: bool| {
            let mut z = json!({"tx0": a, "tx1": b, "section": i, "label": s.label, "intensity": s.intensity});
            if let Some(f) = &s.function {
                z["function"] = json!(f);
            }
            if free {
                z["free_play"] = json!(true);
            }
            z
        };
        let mut cur = tx0;
        for &(ca, cb) in &free_cols {
            if ca > cur {
                zones.push(zone(cur, ca, false));
            }
            zones.push(zone(ca, cb, true));
            cur = cb;
        }
        if cur < tx1 || free_cols.is_empty() {
            zones.push(zone(cur, tx1, s.free_play));
        }
        // The checkpoint stands at its sample's column (13 sec 4 resumes the song there). Geometry
        // keeps the first beat's column solid; should it not be, the first beat of the section
        // whose column is solid takes it, so column and sample never drift apart (SPEC-NOTES 34g).
        let solid =
            |x: i64| (0..width).contains(&x) && st.cols[x as usize].top.is_some() && !st.cols[x as usize].hazard;
        let first = if song.n() > 0 { s.start_beat.min(song.n() - 1) } else { 0 };
        let last = if song.n() > 0 { s.end_beat.clamp(first + 1, song.n()) } else { 1 };
        let spot = (first..last).find_map(|k| {
            let smp = if song.n() > 0 { song.beats[k] } else { 0 };
            let x = runner.col(sample_to_tick(smp)).max(0);
            solid(x).then_some((x, smp))
        });
        if let Some((x, smp)) = spot {
            checkpoints.push(json!({"tx": x, "ty": st.cols[x as usize].top.unwrap(), "sample": smp, "section": i}));
        }
    }
    // Collectibles (10 sec 9).
    let mut collectibles = Vec::new();
    if inp.params.collectibles {
        let mut rng = Pcg32::from_seed(derive_seed(&level_key, "gen/collectibles", 0));
        let used: Vec<i64> = st.acts.iter().map(|a| a.t).collect();
        let diff = difficulty(inp.params.difficulty);
        for s in &plan.sections {
            let (a, b) = (s.start_sample, s.end_sample);
            let mut cands: Vec<(i64, i64, i64)> = Vec::new();
            for &(smp, strength) in &song.onsets {
                if smp < a || smp >= b || song.rank(strength) < 600 {
                    continue;
                }
                let t = sample_to_tick(smp);
                if t <= plan.start_tick || t >= plan.end_tick {
                    continue;
                }
                let near = used.partition_point(|&u| u < t - 5);
                if used.get(near).is_some_and(|&u| u <= t + 5) {
                    continue;
                }
                let Some(&(x, y)) = ver.golden_xy.get((t - plan.start_tick) as usize) else { continue };
                let cy = y + U / 2;
                let (cx, cty) = (col(x + p.hitbox_w as i64 / 2), cy.div_euclid(U));
                let mut near_hazard = false;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        if grid.get(cx + dx, cty + dy) == HAZARD {
                            near_hazard = true;
                        }
                    }
                }
                if !near_hazard {
                    cands.push((smp, x, cy));
                }
            }
            let rho_eff = diff.rate_milli as i128 * (400_000 + 600 * s.intensity as i128);
            let cap = (rho_eff * (b - a).max(0) as i128 / (1_000_000_000i128 * SR as i128)) as usize;
            if cands.len() > cap {
                rng.shuffle(&mut cands);
                cands.truncate(cap);
                cands.sort();
            }
            for (smp, x, y) in cands {
                collectibles.push(json!({"x": x, "y": y, "sample": smp}));
            }
        }
    }
    let level = json!({
        "schema": "mpe.level/1",
        "level_key": level_key,
        "plan_key": plan_key,
        "gen_version": GEN_VERSION,
        "inputs": {
            "beats_id": inp.beats_id,
            "structure_id": inp.structure_id,
            "override_id": inp.override_id,
            "physics_id": inp.physics_id,
            "rules_id": inp.rules.id(),
            "params": inp.params.to_json(),
        },
        "grid": {"width": grid.width, "height": grid.height, "origin_ty": ORIGIN_TY, "rle": grid.encode_rle()},
        "spawn": {"x": SPAWN_X, "y": FLOOR_TY * U},
        "start_tick": plan.start_tick,
        "goal": {"tx": built.goal.0, "ty": built.goal.1},
        "actions": actions,
        "collectibles": collectibles,
        "checkpoints": checkpoints,
        "zones": zones,
        "diagnostics": diags,
    });
    let mut level = level;
    if let Some(t) = inp.transfer {
        level["inputs"]["alignment_id"] = json!(t.alignment_id);
        level["inputs"]["reference_level_key"] = json!(t.reference_level_key);
    }
    let report = ver.report(&level_key, st.acts.len());
    let mut plan = plan;
    // A flat fallback is a jump at the same height: it is kept as a level-height gap, the
    // move nearest it in the plan's verbs (SPEC-NOTES 95d).
    plan.placed = Some(
        st.acts
            .iter()
            .map(|a| {
                let (verb, class) = if a.flat { (plan::Verb::Gap, plan::Class::Flat) } else { (a.verb, a.class) };
                plan::Planned { verb, class, ..plan.actions[a.idx] }
            })
            .collect(),
    );
    Outcome::ok(GenOutput { level, report, plan }, diags)
}
