//! Autotile masks (11 sec 5).

use mpe_core::grid::{Grid, EMPTY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Bitmask4,
    Blob47,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Bitmask4 => "bitmask4",
            Mode::Blob47 => "blob47",
        }
    }
}

const N: u32 = 1;
const NE: u32 = 2;
const E: u32 = 4;
const SE: u32 = 8;
const S: u32 = 16;
const SW: u32 = 32;
const W: u32 = 64;
const NW: u32 = 128;

/// Drops each corner bit whose two edge bits are not both set.
pub fn reduce_blob(m: u32) -> u32 {
    let mut r = m & (N | E | S | W);
    for (c, a, b) in [(NE, N, E), (SE, S, E), (SW, S, W), (NW, N, W)] {
        if m & c != 0 && m & a != 0 && m & b != 0 {
            r |= c;
        }
    }
    r
}

/// Every valid key of a mode, ascending: 16 for bitmask4, 47 for blob47.
pub fn masks(mode: Mode) -> Vec<u32> {
    match mode {
        Mode::Bitmask4 => (0..16).collect(),
        Mode::Blob47 => {
            let mut v: Vec<u32> = (0..256).map(reduce_blob).collect();
            v.sort_unstable();
            v.dedup();
            v
        }
    }
}

/// Whether the neighbour at `(col, ty)` matches `code`. Outside the grid: matching below the
/// bottom row and past the left and right edges, empty above the top.
fn matches(g: &Grid, col: i64, ty: i64, code: u8) -> bool {
    let row = ty - g.origin_ty as i64;
    if row >= g.height as i64 {
        return false;
    }
    if row < 0 || col < 0 || col >= g.width as i64 {
        return true;
    }
    code != EMPTY && g.get(col, ty) == code
}

/// The mask of the cell at `(col, ty)` for its own code.
pub fn mask(g: &Grid, col: i64, ty: i64, mode: Mode) -> u32 {
    let code = g.get(col, ty);
    let m = |dx: i64, dy: i64| matches(g, col + dx, ty + dy, code);
    match mode {
        Mode::Bitmask4 => {
            (m(0, 1) as u32) | ((m(1, 0) as u32) << 1) | ((m(0, -1) as u32) << 2) | ((m(-1, 0) as u32) << 3)
        }
        Mode::Blob47 => {
            let raw =
                [(0, 1, N), (1, 1, NE), (1, 0, E), (1, -1, SE), (0, -1, S), (-1, -1, SW), (-1, 0, W), (-1, 1, NW)]
                    .iter()
                    .filter(|(dx, dy, _)| m(*dx, *dy))
                    .fold(0, |a, (_, _, b)| a | b);
            reduce_blob(raw)
        }
    }
}
