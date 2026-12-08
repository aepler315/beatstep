//! The level under construction as a heightmap, and the runner model `X(t)` (10 sec 2.1).

use mpe_core::grid::{Grid, HAZARD, SOLID};
use mpe_physics::sim::col;
use mpe_physics::{step, Body, Input, PhysicsProfile, Tiles, U};

/// Standing row of the base ground (10 sec 2.3).
pub const FLOOR_TY: i64 = 4;
pub const ORIGIN_TY: i64 = 0;
/// Kill plane used by the generator; matches `GridWorld::new` on a grid with `origin_ty = 0`.
pub const KILL_Y: i64 = (ORIGIN_TY - 4) * U;

/// One column: `top` is the standing row (solid from the grid's bottom up to `top − 1`), `None`
/// is a pit. `hazard` puts a hazard tile on the standing row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Col {
    pub top: Option<i64>,
    pub hazard: bool,
}

impl Col {
    pub fn ground(ty: i64) -> Col {
        Col { top: Some(ty), hazard: false }
    }
}

/// Committed columns plus provisional ground at `tail_top` beyond them.
pub struct HeightWorld<'a> {
    pub cols: &'a [Col],
    /// Candidate columns appended after `cols`.
    pub extra: &'a [Col],
    pub tail_top: i64,
}

impl HeightWorld<'_> {
    #[inline]
    fn col_at(&self, tx: i64) -> Col {
        let n = self.cols.len() as i64;
        if tx < n {
            self.cols[tx as usize]
        } else if tx < n + self.extra.len() as i64 {
            self.extra[(tx - n) as usize]
        } else {
            Col::ground(self.tail_top)
        }
    }
}

impl Tiles for HeightWorld<'_> {
    #[inline]
    fn tile(&self, tx: i64, ty: i64) -> u8 {
        if tx < 0 || ty < ORIGIN_TY {
            return 0;
        }
        let c = self.col_at(tx);
        match c.top {
            Some(top) if ty < top => SOLID,
            Some(top) if ty == top && c.hazard => HAZARD,
            _ => 0,
        }
    }
    fn kill_y(&self) -> i64 {
        KILL_Y
    }
}

/// Encode columns into the collision grid.
pub fn to_grid(cols: &[Col], height: i64) -> Grid {
    let mut g = Grid::new(cols.len() as u32, height as u32, ORIGIN_TY as i32);
    for (x, c) in cols.iter().enumerate() {
        if let Some(top) = c.top {
            for ty in ORIGIN_TY..top.min(ORIGIN_TY + height) {
                g.set(x as i64, ty, SOLID);
            }
            if c.hazard && top < ORIGIN_TY + height {
                g.set(x as i64, top, HAZARD);
            }
        }
    }
    g
}

/// Flat infinite ground at one row, for the runner model.
struct Flat(i64);
impl Tiles for Flat {
    fn tile(&self, _tx: i64, ty: i64) -> u8 {
        if ty < self.0 {
            SOLID
        } else {
            0
        }
    }
    fn kill_y(&self) -> i64 {
        i64::MIN / 4
    }
}

/// `X(t)`: golden horizontal position while holding right from `start_tick` (10 sec 2.1).
#[derive(Debug, Clone)]
pub struct Runner {
    pub start_tick: i64,
    xs: Vec<i64>,
    speed: i64,
    /// Velocity at the last simulated tick; below `speed` when the acceleration outlasts `xs`.
    vx: i64,
    accel: i64,
}

impl Runner {
    pub fn new(p: &PhysicsProfile, start_tick: i64, spawn_x: i64) -> Runner {
        let mut b = Body::new(spawn_x, FLOOR_TY * U, true);
        let w = Flat(FLOOR_TY);
        let mut xs = vec![b.x];
        // Accelerate until the speed settles (a few hundred ticks at most for any sane profile).
        for _ in 0..4800 {
            step(&mut b, p, &w, Input::right(false));
            xs.push(b.x);
            if b.vx == p.run_speed {
                break;
            }
        }
        Runner { start_tick, xs, speed: p.run_speed as i64, vx: b.vx as i64, accel: p.ground_accel as i64 }
    }

    pub fn x(&self, t: i64) -> i64 {
        let k = t - self.start_tick;
        if k <= 0 {
            return self.xs[0];
        }
        let last = self.xs.len() as i64 - 1;
        if k <= last {
            return self.xs[k as usize];
        }
        let x0 = self.xs[last as usize];
        let i = k - last;
        if self.vx >= self.speed {
            return x0 + self.speed * i;
        }
        // Still accelerating on flat ground: tick j after the last one moves by
        // `min(vx + j·accel, speed)`, exactly as `step` does (10 sec 2.1).
        if self.accel <= 0 {
            return x0 + self.vx * i;
        }
        let ramp = |n: i64| -> i128 {
            let n = n as i128;
            self.vx as i128 * n + self.accel as i128 * n * (n + 1) / 2
        };
        // First tick that reaches `speed`.
        let m = (self.speed - self.vx + self.accel - 1) / self.accel;
        let dx = if i < m { ramp(i) } else { ramp(m - 1) + self.speed as i128 * (i - m + 1) as i128 };
        (x0 as i128 + dx).clamp(i64::MIN as i128, i64::MAX as i128) as i64
    }

    pub fn col(&self, t: i64) -> i64 {
        col(self.x(t))
    }

    /// Ticks after `start_tick` until the runner moves at run speed. `X(t)` models ground
    /// acceleration only, so the plan places no airborne action before this (SPEC-NOTES 34j).
    /// `i64::MAX / 4` when it never gets there (no ground acceleration).
    pub fn settle_ticks(&self) -> i64 {
        let last = self.xs.len() as i64 - 1;
        if self.vx >= self.speed {
            return last;
        }
        if self.accel <= 0 {
            return i64::MAX / 4;
        }
        last + (self.speed - self.vx + self.accel - 1) / self.accel
    }
}
