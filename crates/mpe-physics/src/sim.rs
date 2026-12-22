//! The normative tick (spec 09 sec 3) and swept tile collision (sec 4).

use crate::profile::{PhysicsProfile, U};
use mpe_core::grid::{Grid, HAZARD, ONE_WAY, SOLID};

/// Anything that can answer "what tile is at (tx, ty)". Codes as in the collision grid.
pub trait Tiles {
    fn tile(&self, tx: i64, ty: i64) -> u8;
    /// Bodies below this height (units) die.
    fn kill_y(&self) -> i64;
}

/// A level grid placed at column 0, plus a kill plane.
pub struct GridWorld<'a> {
    pub grid: &'a Grid,
    pub kill_y: i64,
}

impl<'a> GridWorld<'a> {
    /// Kill plane 4 tiles below the grid's bottom row.
    pub fn new(grid: &'a Grid) -> Self {
        GridWorld { grid, kill_y: (grid.origin_ty as i64 - 4) * U }
    }
}

impl Tiles for GridWorld<'_> {
    #[inline]
    fn tile(&self, tx: i64, ty: i64) -> u8 {
        self.grid.get(tx, ty)
    }
    fn kill_y(&self) -> i64 {
        self.kill_y
    }
}

/// Sparse world for tests and the reference vectors: sets of tiles, like `physics_ref.World`.
#[derive(Default, Clone)]
pub struct SetWorld {
    pub solid: std::collections::BTreeSet<(i64, i64)>,
    pub oneway: std::collections::BTreeSet<(i64, i64)>,
    pub hazard: std::collections::BTreeSet<(i64, i64)>,
    pub kill_y: i64,
}

impl SetWorld {
    pub fn new() -> Self {
        SetWorld { kill_y: -20 * U, ..Default::default() }
    }
}

impl Tiles for SetWorld {
    fn tile(&self, tx: i64, ty: i64) -> u8 {
        if self.solid.contains(&(tx, ty)) {
            SOLID
        } else if self.oneway.contains(&(tx, ty)) {
            ONE_WAY
        } else if self.hazard.contains(&(tx, ty)) {
            HAZARD
        } else {
            0
        }
    }
    fn kill_y(&self) -> i64 {
        self.kill_y
    }
}

/// Empty infinite world with a very deep kill plane (used for free flight).
pub struct Void;
impl Tiles for Void {
    fn tile(&self, _: i64, _: i64) -> u8 {
        0
    }
    fn kill_y(&self) -> i64 {
        -1_000_000_000_000
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Input {
    pub left: bool,
    pub right: bool,
    pub jump: bool,
}

impl Input {
    pub const NONE: Input = Input { left: false, right: false, jump: false };
    pub fn right(jump: bool) -> Self {
        Input { left: false, right: true, jump }
    }
    pub fn left(jump: bool) -> Self {
        Input { left: true, right: false, jump }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Body {
    pub x: i64,
    pub y: i64,
    pub vx: i32,
    pub vy: i32,
    pub grounded: bool,
    pub coyote: u16,
    pub buffer: u16,
    pub air_left: u8,
    pub dead: bool,
    pub prev_jump_held: bool,
}

impl Body {
    pub fn new(x: i64, y: i64, grounded: bool) -> Self {
        Body { x, y, vx: 0, vy: 0, grounded, coyote: 0, buffer: 0, air_left: 0, dead: false, prev_jump_held: false }
    }
    /// `[x, y, vx, vy, grounded]`, the row format of the reference trace.
    pub fn snapshot(&self) -> [i64; 5] {
        [self.x, self.y, self.vx as i64, self.vy as i64, self.grounded as i64]
    }
}

#[inline]
pub fn col(v: i64) -> i64 {
    v.div_euclid(U)
}

#[inline]
fn is_solid(c: u8) -> bool {
    c == SOLID
}

/// Advance one tick. Order is normative.
pub fn step<W: Tiles>(b: &mut Body, p: &PhysicsProfile, w: &W, inp: Input) {
    if b.dead {
        return;
    }
    let jump_edge = inp.jump && !b.prev_jump_held;
    b.prev_jump_held = inp.jump;
    // 1. horizontal velocity
    let dir = inp.right as i32 - inp.left as i32;
    let target = dir * p.run_speed;
    let a = if b.grounded {
        if dir != 0 {
            p.ground_accel
        } else {
            p.ground_decel
        }
    } else {
        p.air_accel
    };
    if b.vx < target {
        b.vx = (b.vx + a).min(target);
    } else if b.vx > target {
        b.vx = (b.vx - a).max(target);
    }
    // 2. jump
    if jump_edge {
        b.buffer = p.jump_buffer_ticks + 1;
    }
    if b.buffer > 0 {
        if b.grounded || b.coyote > 0 {
            b.vy = p.jump_velocity;
            b.grounded = false;
            b.coyote = 0;
            b.buffer = 0;
        } else if jump_edge && b.air_left > 0 {
            b.vy = p.jump_velocity;
            b.air_left -= 1;
            b.buffer = 0;
        }
    }
    if b.buffer > 0 {
        b.buffer -= 1;
    }
    // 3. gravity
    if !b.grounded {
        let g = if b.vy > 0 {
            if inp.jump {
                p.gravity_up
            } else {
                p.gravity_release
            }
        } else {
            p.gravity_down
        };
        b.vy = (b.vy - g).max(-p.max_fall);
    }
    // 4. move x then y
    move_x(b, p, w);
    let landed = move_y(b, p, w);
    // 5. ground state
    let was_grounded = b.grounded;
    b.grounded = landed || (b.vy <= 0 && floor_below(b, p, w));
    if b.grounded {
        b.vy = 0;
        b.air_left = p.air_jumps;
        b.coyote = p.coyote_ticks;
    } else if was_grounded {
        b.coyote = p.coyote_ticks;
    } else if b.coyote > 0 {
        b.coyote -= 1;
    }
    // 6. death
    if b.y < w.kill_y() || overlaps(b, p, w, HAZARD) {
        b.dead = true;
    }
}

fn move_x<W: Tiles>(b: &mut Body, p: &PhysicsProfile, w: &W) {
    let dx = b.vx as i64;
    if dx == 0 {
        return;
    }
    let (r0, r1) = (col(b.y), col(b.y + p.hitbox_h as i64 - 1));
    let hw = p.hitbox_w as i64;
    if dx > 0 {
        let edge = b.x + hw - 1;
        for c in col(edge) + 1..=col(edge + dx) {
            if (r0..=r1).any(|r| is_solid(w.tile(c, r))) {
                b.x = c * U - hw;
                b.vx = 0;
                return;
            }
        }
    } else {
        let mut c = col(b.x) - 1;
        let stop = col(b.x + dx);
        while c >= stop {
            if (r0..=r1).any(|r| is_solid(w.tile(c, r))) {
                b.x = (c + 1) * U;
                b.vx = 0;
                return;
            }
            c -= 1;
        }
    }
    b.x += dx;
}

fn move_y<W: Tiles>(b: &mut Body, p: &PhysicsProfile, w: &W) -> bool {
    let dy = b.vy as i64;
    if dy == 0 {
        return false;
    }
    let (c0, c1) = (col(b.x), col(b.x + p.hitbox_w as i64 - 1));
    if dy < 0 {
        let mut r = col(b.y) - 1;
        let stop = col(b.y + dy);
        while r >= stop {
            if (c0..=c1).any(|c| {
                let t = w.tile(c, r);
                t == SOLID || t == ONE_WAY
            }) {
                b.y = (r + 1) * U;
                b.vy = 0;
                return true;
            }
            r -= 1;
        }
    } else {
        let hh = p.hitbox_h as i64;
        let top = b.y + hh - 1;
        for r in col(top) + 1..=col(top + dy) {
            if (c0..=c1).any(|c| is_solid(w.tile(c, r))) {
                b.y = r * U - hh;
                b.vy = 0;
                return false;
            }
        }
    }
    b.y += dy;
    false
}

fn floor_below<W: Tiles>(b: &Body, p: &PhysicsProfile, w: &W) -> bool {
    if b.y.rem_euclid(U) != 0 {
        return false;
    }
    let r = b.y.div_euclid(U) - 1;
    (col(b.x)..=col(b.x + p.hitbox_w as i64 - 1)).any(|c| {
        let t = w.tile(c, r);
        t == SOLID || t == ONE_WAY
    })
}

fn overlaps<W: Tiles>(b: &Body, p: &PhysicsProfile, w: &W, code: u8) -> bool {
    let (c0, c1) = (col(b.x), col(b.x + p.hitbox_w as i64 - 1));
    let (r0, r1) = (col(b.y), col(b.y + p.hitbox_h as i64 - 1));
    (c0..=c1).any(|c| (r0..=r1).any(|r| w.tile(c, r) == code))
}

/// True if the body's hitbox overlaps any solid cell (used by tunneling tests and the verifier).
pub fn overlaps_solid<W: Tiles>(b: &Body, p: &PhysicsProfile, w: &W) -> bool {
    overlaps(b, p, w, SOLID)
}
