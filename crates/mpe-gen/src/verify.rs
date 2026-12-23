//! Verification on the finished collision grid (10 sec 8).

use crate::geom::{chain_probes, prev_press, probes, run_chain, run_jump, Act, Kind, RunEnd};
use crate::world::FLOOR_TY;
use mpe_core::grid::Grid;
use mpe_core::sha256_hex;
use mpe_physics::reach::{softlocks_fast, ReachParams, Segment};
use mpe_physics::{step, Body, GridWorld, Input, PhysicsProfile, U};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub check: &'static str,
    /// Index into the level's action list.
    pub action: Option<usize>,
    pub detail: String,
}

pub struct Verified {
    pub passed: bool,
    pub failures: Vec<Failure>,
    pub reached_goal: bool,
    pub death_tick: Option<i64>,
    pub takeoffs_on_tick: usize,
    pub trace_sha256: String,
    /// `(early_ok, late_ok)` per judged action, by action index.
    pub forgiveness: Vec<(usize, i64, i64)>,
    pub softlocks: Vec<Segment>,
    /// Golden `(x, y)` from `start_tick` on.
    pub golden_xy: Vec<(i64, i64)>,
}

pub struct VerifyInput<'a> {
    pub p: &'a PhysicsProfile,
    pub grid: &'a Grid,
    pub acts: &'a [Act],
    pub spawn: Body,
    pub start_tick: i64,
    pub goal: (i64, i64),
    pub end_tick: i64,
    pub full_hold: u32,
    /// Skip the reachability graph (used only by benchmarks that time it separately).
    pub softlocks: bool,
}

pub fn verify(v: &VerifyInput) -> Verified {
    let p = v.p;
    let world = GridWorld::new(v.grid);
    let w = p.hitbox_w as i64;
    let mut failures = Vec::new();
    // Ticks at which the sweep needs a golden snapshot.
    let mut need: BTreeMap<i64, Option<Body>> = BTreeMap::new();
    for a in v.acts {
        if a.kind == Kind::Jump {
            need.insert(a.t - a.early, None);
        } else {
            need.insert(a.land_tick, None);
        }
        // the start of the buffered-press check of the action after this one
        need.insert(a.t, None);
    }
    let jumps: Vec<usize> = (0..v.acts.len()).filter(|&i| v.acts[i].kind == Kind::Jump).collect();
    let mut b = v.spawn;
    let mut trace = Vec::new();
    let mut xy = vec![(b.x, b.y)];
    let mut tracking: Option<(usize, bool)> = None;
    let mut next_jump = 0;
    let mut on_tick = 0;
    let mut reached = false;
    let mut death = None;
    let mut landings: BTreeMap<usize, (i64, i64)> = BTreeMap::new();
    let mut k = v.start_tick;
    let stop = v.end_tick + 4 * 240;
    let mut press_end = i64::MIN;
    while k < stop {
        if let Some(slot) = need.get_mut(&k) {
            *slot = Some(b);
        }
        if next_jump < jumps.len() && v.acts[jumps[next_jump]].t == k {
            let a = &v.acts[jumps[next_jump]];
            press_end = k + a.hold as i64;
            tracking = Some((jumps[next_jump], false));
            next_jump += 1;
        }
        let jump = k < press_end;
        step(&mut b, p, &world, Input::right(jump));
        k += 1;
        for val in [k, b.x, b.y, b.vx as i64, b.vy as i64, b.grounded as i64, b.dead as i64] {
            trace.extend_from_slice(&val.to_be_bytes());
        }
        xy.push((b.x, b.y));
        if let Some((ai, took)) = tracking {
            if !took && b.vy > 0 {
                tracking = Some((ai, true));
                if k == v.acts[ai].t + 1 {
                    on_tick += 1;
                }
            } else if took && b.grounded {
                landings.insert(ai, (k, b.y.div_euclid(U)));
                tracking = None;
            }
        }
        if b.dead {
            death = Some(k);
            break;
        }
        if b.x + w > v.goal.0 * U {
            reached = true;
            break;
        }
    }
    if !reached {
        failures.push(Failure {
            check: "golden",
            action: None,
            detail: match death {
                Some(t) => format!("golden path dies at tick {t}"),
                None => "golden path does not reach the goal".into(),
            },
        });
    }
    for (i, a) in v.acts.iter().enumerate() {
        let ok = match a.kind {
            Kind::Jump => landings.get(&i) == Some(&(a.land_tick, a.land_ty)),
            Kind::Drop => need.get(&a.land_tick).copied().flatten().is_some_and(|s| s.grounded && s.y == a.land_ty * U),
        };
        if !ok && death.is_none_or(|d| d > a.t) {
            failures.push(Failure {
                check: "golden_landing",
                action: Some(i),
                detail: format!("landing {:?} differs from stored ({}, {})", landings.get(&i), a.land_tick, a.land_ty),
            });
        }
    }
    // Window sweep (10 sec 8.2).
    let mut forgiveness = Vec::new();
    // Latest landing of each action within its hold band: a jump's from its sweep, a walk-off's
    // golden landing.
    let mut latest_of: BTreeMap<usize, i64> = BTreeMap::new();
    for (i, a) in v.acts.iter().enumerate() {
        if a.kind != Kind::Jump {
            latest_of.insert(i, a.land_tick);
            continue;
        }
        let t0 = a.t - a.early;
        let Some(Some(b0)) = need.get(&t0).copied() else {
            failures.push(Failure { check: "window", action: Some(i), detail: "golden path never got there".into() });
            continue;
        };
        let need_x = if a.flat { i64::MIN } else { a.a * U };
        let mut ok_at: BTreeMap<i64, bool> = BTreeMap::new();
        let mut all = true;
        let mut latest = i64::MIN;
        for pr in probes(a.early, a.late, a.hold, a.hold_min, a.hold_seq, v.full_hold) {
            let end = run_jump(p, &world, b0, t0, a.t, pr);
            let good = matches!(end, RunEnd::Landed { ty, x, .. } if ty == a.land_ty && x + w > need_x);
            if let (true, RunEnd::Landed { tick, .. }) = (pr.hold <= a.hold_seq, end) {
                latest = latest.max(tick);
            }
            if pr.hold == a.hold {
                ok_at.insert(pr.off, good);
            }
            all &= good;
        }
        // Buffered presses (C6, SPEC-NOTES 34o): a press before the previous action's latest
        // landing takes off on that landing with what is left of its hold, and must still land.
        let prev = i.checked_sub(1).and_then(|j| Some((j, latest_of.get(&j).copied()?)));
        if let Some((j, lp)) = prev.filter(|&(_, lp)| lp > t0) {
            let pa = &v.acts[j];
            match need.get(&pa.t).copied().flatten() {
                Some(pre) => {
                    for pr in chain_probes(a.early, a.late, a.t, lp, a.hold_min, a.hold_seq) {
                        let end = run_chain(p, &world, pre, pa.t, prev_press(pa), a.t, pr);
                        let good = matches!(end, RunEnd::Landed { ty, x, .. } if ty == a.land_ty && x + w > need_x);
                        if let (true, RunEnd::Landed { tick, .. }) = (pr.hold <= a.hold_seq, end) {
                            latest = latest.max(tick);
                        }
                        if !good {
                            failures.push(Failure {
                                check: "buffered",
                                action: Some(i),
                                detail: format!(
                                    "a press at {} held {} ticks, buffered until the previous landing (up to {lp}), ends {end:?}",
                                    a.t + pr.off,
                                    pr.hold
                                ),
                            });
                            break;
                        }
                    }
                }
                None => failures.push(Failure {
                    check: "buffered",
                    action: Some(i),
                    detail: "golden path never got to the previous action".into(),
                }),
            }
        }
        latest_of.insert(i, latest);
        // Sequencing (C6): the latest landing within the hold band must still leave the next
        // jump's earliest press inside the jump buffer.
        if let Some(b) = v.acts.get(i + 1).filter(|b| b.kind == Kind::Jump && latest > i64::MIN) {
            let buffer = p.jump_buffer_ticks as i64;
            if latest > b.t - b.early + buffer {
                failures.push(Failure {
                    check: "sequencing",
                    action: Some(i),
                    detail: format!(
                        "latest landing {latest} (hold up to {}) comes after the next press at {} plus the {buffer}-tick buffer",
                        a.hold_seq,
                        b.t - b.early
                    ),
                });
            }
        }
        let early_ok = (0..=a.early).take_while(|&e| ok_at.get(&-e) == Some(&true)).last().unwrap_or(0);
        let late_ok = (0..=a.late).take_while(|&e| ok_at.get(&e) == Some(&true)).last().unwrap_or(0);
        forgiveness.push((i, early_ok, late_ok));
        if !all {
            failures.push(Failure {
                check: "window",
                action: Some(i),
                detail: format!("window sweep fails (early ok {early_ok}/{}, late ok {late_ok}/{})", a.early, a.late),
            });
        }
    }
    // Softlocks (10 sec 8.3).
    let mut softlocks = Vec::new();
    if v.softlocks {
        let r = softlocks_fast(v.grid, p, &ReachParams::default(), (v.spawn.x, FLOOR_TY), (v.goal.0 * U, v.goal.1));
        match r {
            Some(list) => softlocks = list,
            None => failures.push(Failure {
                check: "softlock",
                action: None,
                detail: "spawn or goal is not on a standing segment".into(),
            }),
        }
        for s in &softlocks {
            let owner = owner_of(v.acts, s);
            failures.push(Failure {
                check: "softlock",
                action: owner,
                detail: format!("segment row {} columns {}..{} cannot reach the goal", s.ty, s.c0, s.c1),
            });
        }
    }
    Verified {
        passed: failures.is_empty(),
        failures,
        reached_goal: reached,
        death_tick: death,
        takeoffs_on_tick: on_tick,
        trace_sha256: sha256_hex(&trace),
        forgiveness,
        softlocks,
        golden_xy: xy,
    }
}

/// The action whose gap holds the segment, else the last action landing at or before it.
pub fn owner_of(acts: &[Act], s: &Segment) -> Option<usize> {
    for (i, a) in acts.iter().enumerate() {
        if let Some((c0, c1, _)) = a.pit {
            if s.c0 <= c1 && s.c1 >= c0 {
                return Some(i);
            }
        }
    }
    acts.iter().rposition(|a| a.a <= s.c0)
}

impl Verified {
    pub fn report(&self, level_key: &str, actions: usize) -> Value {
        json!({
            "schema": "mpe.verify/1",
            "level_key": level_key,
            "passed": self.passed,
            "golden": {
                "reached_goal": self.reached_goal,
                "death_tick": self.death_tick,
                "takeoffs_on_tick": self.takeoffs_on_tick,
                "actions": actions,
                "trace_sha256": self.trace_sha256,
            },
            "forgiveness": self.forgiveness.iter().map(|&(i, e, l)| json!([i, e, l])).collect::<Vec<_>>(),
            "softlock_free": self.softlocks.is_empty() && !self.failures.iter().any(|f| f.check == "softlock"),
            "failures": self.failures.iter().map(|f| {
                let mut o = json!({"check": f.check, "detail": f.detail});
                if let Some(a) = f.action { o["action"] = json!(a); }
                o
            }).collect::<Vec<_>>(),
        })
    }
}
