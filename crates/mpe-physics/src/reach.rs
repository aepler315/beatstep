//! Reachability graph over standing segments (spec 09 sec 6).
//!
//! Edges come from full simulation of a sampled set of takeoffs, holds and four horizontal
//! policies, so the graph under-approximates true reachability: every edge it finds is real.

use crate::jump::full_hold_ticks;
use crate::profile::{PhysicsProfile, U};
use crate::sim::{col, step, Body, GridWorld, Input};
use mpe_core::grid::{Grid, EMPTY, ONE_WAY, SOLID};

/// Maximal run of standable columns at height `ty` (the player's feet at `y = ty·U`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Segment {
    pub ty: i64,
    pub c0: i64,
    /// Inclusive last column.
    pub c1: i64,
}

impl Segment {
    pub fn width(&self) -> i64 {
        self.c1 - self.c0 + 1
    }
    pub fn contains_col(&self, c: i64) -> bool {
        c >= self.c0 && c <= self.c1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    RunRight,
    RunLeft,
    WalkOffRight,
    WalkOffLeft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub policy: Policy,
    pub hold: u32,
    pub takeoff_x: i64,
    pub ticks: u32,
}

pub struct ReachGraph {
    pub segments: Vec<Segment>,
    pub edges: Vec<Edge>,
    /// `adj[a]` = sorted unique targets.
    pub adj: Vec<Vec<usize>>,
    /// Segments from which walking off either side (or any explored move) leads to death.
    pub lethal_exit: Vec<bool>,
}

/// Find standing segments (09 sec 6.1).
pub fn standing_segments(grid: &Grid, p: &PhysicsProfile) -> Vec<Segment> {
    let body_rows = (p.hitbox_h as i64 + U - 1) / U;
    let min_width = (p.hitbox_w as i64 + U - 1) / U;
    let mut segs = Vec::new();
    let top = grid.origin_ty as i64 + grid.height as i64;
    for ty in grid.origin_ty as i64 + 1..=top {
        let mut run_start: Option<i64> = None;
        for c in 0..=grid.width as i64 {
            let ok = c < grid.width as i64 && {
                let below = grid.get(c, ty - 1);
                (below == SOLID || below == ONE_WAY) && (0..body_rows).all(|k| grid.get(c, ty + k) == EMPTY)
            };
            match (ok, run_start) {
                (true, None) => run_start = Some(c),
                (false, Some(s)) => {
                    if c - s >= min_width {
                        segs.push(Segment { ty, c0: s, c1: c - 1 });
                    }
                    run_start = None;
                }
                _ => {}
            }
        }
    }
    segs.sort();
    segs
}

/// Index of the segment the body is standing on, if any.
fn segment_at(segs: &[Segment], b: &Body, p: &PhysicsProfile) -> Option<usize> {
    if !b.grounded || b.y.rem_euclid(U) != 0 {
        return None;
    }
    let ty = b.y.div_euclid(U);
    let center = col(b.x + p.hitbox_w as i64 / 2);
    let (c0, c1) = (col(b.x), col(b.x + p.hitbox_w as i64 - 1));
    let lo = segs.partition_point(|s| s.ty < ty);
    let mut fallback = None;
    for (i, s) in segs[lo..].iter().enumerate() {
        if s.ty != ty {
            break;
        }
        if s.contains_col(center) {
            return Some(lo + i);
        }
        if fallback.is_none() && s.c0 <= c1 && s.c1 >= c0 {
            fallback = Some(lo + i);
        }
    }
    fallback
}

/// Outcome of one simulated move from a takeoff.
enum MoveEnd {
    Landed(usize, u32),
    Died,
    Timeout,
}

#[allow(clippy::too_many_arguments)]
fn simulate_move(
    world: &GridWorld,
    segs: &[Segment],
    p: &PhysicsProfile,
    from: usize,
    start_x: i64,
    policy: Policy,
    hold: u32,
    max_ticks: u32,
) -> MoveEnd {
    let s = segs[from];
    let mut b = Body::new(start_x, s.ty * U, true);
    let right = matches!(policy, Policy::RunRight | Policy::WalkOffRight);
    b.vx = if right { p.run_speed } else { -p.run_speed };
    b.coyote = p.coyote_ticks;
    let jump = matches!(policy, Policy::RunRight | Policy::RunLeft);
    let mut left_ground = false;
    for t in 0..max_ticks {
        let held = jump && t < hold;
        let inp = if right { Input::right(held) } else { Input::left(held) };
        step(&mut b, p, world, inp);
        if b.dead {
            return MoveEnd::Died;
        }
        if !b.grounded {
            left_ground = true;
        } else if left_ground {
            return match segment_at(segs, &b, p) {
                Some(seg) => MoveEnd::Landed(seg, t + 1),
                None => MoveEnd::Timeout,
            };
        } else if b.vx == 0 || (jump && t > 0) {
            // Walked into a wall, or a jump that never left the ground (ceiling).
            return MoveEnd::Timeout;
        }
    }
    MoveEnd::Timeout
}

pub struct ReachParams {
    /// Sample every `hold_step` holds (always including 1 and the full hold).
    pub hold_step: u32,
    /// Max ticks per simulated move.
    pub max_ticks: u32,
}

impl Default for ReachParams {
    fn default() -> Self {
        ReachParams { hold_step: 6, max_ticks: 900 }
    }
}

/// Build the graph (09 sec 6.2).
pub fn build_graph(grid: &Grid, p: &PhysicsProfile, params: &ReachParams) -> ReachGraph {
    let world = GridWorld::new(grid);
    let segs = standing_segments(grid, p);
    let full = full_hold_ticks(p).max(1);
    let mut holds: Vec<u32> = (1..=full).step_by(params.hold_step.max(1) as usize).collect();
    if *holds.last().unwrap() != full {
        holds.push(full);
    }
    let w = p.hitbox_w as i64;
    let mut edges = Vec::new();
    let mut lethal_exit = vec![false; segs.len()];
    for (i, s) in segs.iter().enumerate() {
        // Takeoff positions: each column's left edge and right-aligned edge within the segment.
        let mut xs: Vec<i64> = Vec::new();
        for c in s.c0..=s.c1 {
            let left = c * U;
            let right_al = (c + 1) * U - w;
            if left + w <= (s.c1 + 1) * U {
                xs.push(left);
            }
            if right_al >= s.c0 * U {
                xs.push(right_al);
            }
        }
        xs.sort();
        xs.dedup();
        let mut dies = [false; 2];
        for (k, &(policy, x0)) in
            [(Policy::WalkOffRight, (s.c1 + 1) * U - w), (Policy::WalkOffLeft, s.c0 * U)].iter().enumerate()
        {
            match simulate_move(&world, &segs, p, i, x0, policy, 0, params.max_ticks) {
                MoveEnd::Landed(to, ticks) => edges.push(Edge { from: i, to, policy, hold: 0, takeoff_x: x0, ticks }),
                MoveEnd::Died => dies[k] = true,
                MoveEnd::Timeout => {}
            }
        }
        lethal_exit[i] = dies[0] || dies[1];
        for &x0 in &xs {
            for &h in &holds {
                for policy in [Policy::RunRight, Policy::RunLeft] {
                    if let MoveEnd::Landed(to, ticks) =
                        simulate_move(&world, &segs, p, i, x0, policy, h, params.max_ticks)
                    {
                        if to != i {
                            edges.push(Edge { from: i, to, policy, hold: h, takeoff_x: x0, ticks });
                        }
                    }
                }
            }
        }
    }
    let mut adj = vec![Vec::new(); segs.len()];
    for e in &edges {
        adj[e.from].push(e.to);
    }
    for a in adj.iter_mut() {
        a.sort_unstable();
        a.dedup();
    }
    ReachGraph { segments: segs, edges, adj, lethal_exit }
}

impl ReachGraph {
    pub fn segment_of(&self, x: i64, ty: i64, p: &PhysicsProfile) -> Option<usize> {
        let mut b = Body::new(x, ty * U, true);
        b.grounded = true;
        segment_at(&self.segments, &b, p)
    }

    /// Segments reachable from `start` (BFS, sorted).
    pub fn reachable_from(&self, start: usize) -> Vec<bool> {
        let mut seen = vec![false; self.segments.len()];
        let mut q = std::collections::VecDeque::new();
        seen[start] = true;
        q.push_back(start);
        while let Some(a) = q.pop_front() {
            for &b in &self.adj[a] {
                if !seen[b] {
                    seen[b] = true;
                    q.push_back(b);
                }
            }
        }
        seen
    }

    /// Segments that can reach `goal`.
    pub fn can_reach(&self, goal: usize) -> Vec<bool> {
        let mut targets = vec![false; self.segments.len()];
        targets[goal] = true;
        self.can_reach_any(&targets)
    }

    /// Segments that can reach any segment marked in `targets` (reverse BFS; targets included).
    pub fn can_reach_any(&self, targets: &[bool]) -> Vec<bool> {
        let mut radj = vec![Vec::new(); self.segments.len()];
        for (a, ts) in self.adj.iter().enumerate() {
            for &b in ts {
                radj[b].push(a);
            }
        }
        let mut seen = vec![false; self.segments.len()];
        let mut q = std::collections::VecDeque::new();
        for (i, &t) in targets.iter().enumerate() {
            if t {
                seen[i] = true;
                q.push_back(i);
            }
        }
        while let Some(a) = q.pop_front() {
            for &b in &radj[a] {
                if !seen[b] {
                    seen[b] = true;
                    q.push_back(b);
                }
            }
        }
        seen
    }

    /// Softlocks (09 sec 6.3): reachable segments from which the player can neither reach the goal
    /// nor die. A segment that can reach a lethal-exit segment can die (go there, fall, respawn).
    pub fn softlocks(&self, spawn: usize, goal: usize) -> Vec<usize> {
        let from_spawn = self.reachable_from(spawn);
        let to_goal = self.can_reach(goal);
        let to_death = self.can_reach_any(&self.lethal_exit);
        (0..self.segments.len()).filter(|&i| from_spawn[i] && !to_goal[i] && !to_death[i]).collect()
    }
}

/// Softlocks without building every edge (10 sec 8.3 at generation speed).
///
/// Returns the same list as `build_graph(grid, p, params).softlocks(spawn, goal)`, with the
/// spawn and goal segments found from body positions; `None` when either is not on a segment.
/// Fast path: walking right to left, a segment is marked good as soon as walking off it is
/// lethal or one simulated move (same moves as `build_graph`) lands on a good segment. When every
/// segment is good there can be no softlock. Otherwise the full graph decides.
pub fn softlocks_fast(
    grid: &Grid,
    p: &PhysicsProfile,
    params: &ReachParams,
    spawn: (i64, i64),
    goal: (i64, i64),
) -> Option<Vec<Segment>> {
    let world = GridWorld::new(grid);
    let segs = standing_segments(grid, p);
    let at = |x: i64, ty: i64| {
        let mut b = Body::new(x, ty * U, true);
        b.grounded = true;
        segment_at(&segs, &b, p)
    };
    let (spawn_i, goal_i) = (at(spawn.0, spawn.1)?, at(goal.0, goal.1)?);
    let full = full_hold_ticks(p).max(1);
    let mut holds: Vec<u32> = (1..=full).step_by(params.hold_step.max(1) as usize).collect();
    if *holds.last().unwrap() != full {
        holds.push(full);
    }
    holds.reverse();
    let w = p.hitbox_w as i64;
    let n = segs.len();
    let mut good = vec![false; n];
    good[goal_i] = true;
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(segs[i].c0), segs[i].ty));
    // Successors found so far, for the fixpoint over segments that were not settled at once.
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &i in &order {
        if good[i] {
            continue;
        }
        let s = segs[i];
        for (policy, x0) in [(Policy::WalkOffRight, (s.c1 + 1) * U - w), (Policy::WalkOffLeft, s.c0 * U)] {
            match simulate_move(&world, &segs, p, i, x0, policy, 0, params.max_ticks) {
                MoveEnd::Died => good[i] = true,
                MoveEnd::Landed(to, _) => succ[i].push(to),
                MoveEnd::Timeout => {}
            }
        }
        if good[i] || succ[i].iter().any(|&t| good[t]) {
            good[i] = true;
            continue;
        }
        let mut xs: Vec<i64> = Vec::new();
        for c in s.c0..=s.c1 {
            if c * U + w <= (s.c1 + 1) * U {
                xs.push(c * U);
            }
            if (c + 1) * U - w >= s.c0 * U {
                xs.push((c + 1) * U - w);
            }
        }
        xs.sort();
        xs.dedup();
        xs.reverse();
        'search: for &x0 in &xs {
            for &h in &holds {
                for policy in [Policy::RunRight, Policy::RunLeft] {
                    if let MoveEnd::Landed(to, _) = simulate_move(&world, &segs, p, i, x0, policy, h, params.max_ticks)
                    {
                        if to != i {
                            if good[to] {
                                good[i] = true;
                                break 'search;
                            }
                            succ[i].push(to);
                        }
                    }
                }
            }
        }
    }
    // Fixpoint over the successors seen.
    loop {
        let mut changed = false;
        for i in 0..n {
            if !good[i] && succ[i].iter().any(|&t| good[t]) {
                good[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if good.iter().all(|&g| g) {
        return Some(Vec::new());
    }
    let g = build_graph(grid, p, params);
    Some(g.softlocks(spawn_i, goal_i).into_iter().map(|i| g.segments[i]).collect())
}
