//! Collision grid encoding (spec 03 sec 5).
//!
//! `width × height` cells, row-major from the bottom row upward, left to right. Cell codes:
//! 0 empty, 1 solid, 2 one-way, 3 hazard. Encoded as run-length pairs `(code, run)` in unsigned
//! LEB128, runs never crossing a row end, then standard base64 without line breaks.

use crate::diag::Diag;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;

pub const EMPTY: u8 = 0;
pub const SOLID: u8 = 1;
pub const ONE_WAY: u8 = 2;
pub const HAZARD: u8 = 3;

/// The most cells a level grid may have to be generated, skinned or played: 32 Mi cells. A
/// skinned grid takes about 9 bytes a cell (the cells plus two `u32` layers), so about 300 MB
/// at the limit, which a browser worker can still hold. A three-hour song at the default run
/// speed and tile band stays far below it.
pub const MAX_LEVEL_CELLS: u64 = 1 << 25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    pub width: u32,
    pub height: u32,
    /// Tile row of the bottom grid row.
    pub origin_ty: i32,
    /// Row-major from the bottom row: `cells[row * width + col]`.
    pub cells: Vec<u8>,
}

impl Grid {
    pub fn new(width: u32, height: u32, origin_ty: i32) -> Self {
        Grid { width, height, origin_ty, cells: vec![EMPTY; width as usize * height as usize] }
    }

    /// Cell at tile coordinates relative to grid column 0 and `origin_ty`. Outside is empty.
    pub fn get(&self, col: i64, ty: i64) -> u8 {
        let row = ty - self.origin_ty as i64;
        if col < 0 || row < 0 || col >= self.width as i64 || row >= self.height as i64 {
            return EMPTY;
        }
        self.cells[row as usize * self.width as usize + col as usize]
    }

    pub fn set(&mut self, col: i64, ty: i64, code: u8) {
        let row = ty - self.origin_ty as i64;
        assert!(col >= 0 && row >= 0 && col < self.width as i64 && row < self.height as i64, "set outside grid");
        self.cells[row as usize * self.width as usize + col as usize] = code;
    }

    pub fn encode_rle(&self) -> String {
        STANDARD.encode(encode_rle_bytes(self.width, &self.cells))
    }
}

fn leb128(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn read_leb128(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    let mut shift = 0u32;
    loop {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        if shift >= 64 {
            return None;
        }
        v |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
    }
}

pub fn encode_rle_bytes(width: u32, cells: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for row in cells.chunks(width as usize) {
        let mut i = 0;
        while i < row.len() {
            let code = row[i];
            let mut j = i + 1;
            while j < row.len() && row[j] == code {
                j += 1;
            }
            leb128(code as u64, &mut out);
            leb128((j - i) as u64, &mut out);
            i = j;
        }
    }
    out
}

/// Decode a grid. Any malformation, including a decoded cell count other than `width × height`,
/// is an `error` (`CORE_GRID_SIZE` or `CORE_GRID_CORRUPT`) because the level cannot load.
pub fn decode_rle(width: u32, height: u32, origin_ty: i32, rle_b64: &str) -> Result<Grid, Diag> {
    let corrupt = |m: &str| Diag::error("CORE_GRID_CORRUPT", m.to_string()).at("grid.rle");
    if width == 0 || height == 0 {
        return Err(corrupt("grid width and height must be at least 1"));
    }
    let total = width as u64 * height as u64;
    if total > 1u64 << 31 {
        return Err(corrupt("grid too large"));
    }
    let bytes = STANDARD.decode(rle_b64.as_bytes()).map_err(|_| corrupt("rle is not valid base64"))?;
    let mut cells = Vec::with_capacity(total as usize);
    let mut pos = 0usize;
    let mut col_in_row: u64 = 0;
    while pos < bytes.len() {
        let code = read_leb128(&bytes, &mut pos).ok_or_else(|| corrupt("truncated LEB128 code"))?;
        let run = read_leb128(&bytes, &mut pos).ok_or_else(|| corrupt("truncated LEB128 run"))?;
        if code > 3 {
            return Err(corrupt("unknown cell code"));
        }
        if run == 0 {
            return Err(corrupt("zero-length run"));
        }
        // `col_in_row < width`, so the subtraction cannot underflow; comparing this way keeps a
        // malformed run near u64::MAX from overflowing the sum.
        if run > width as u64 - col_in_row {
            return Err(corrupt("run crosses a row end"));
        }
        if cells.len() as u64 + run > total {
            return Err(Diag::error("CORE_GRID_SIZE", "decoded cell count exceeds width × height").at("grid.rle"));
        }
        cells.extend(std::iter::repeat_n(code as u8, run as usize));
        col_in_row = (col_in_row + run) % width as u64;
    }
    if cells.len() as u64 != total {
        return Err(Diag::error(
            "CORE_GRID_SIZE",
            format!("decoded {} cells, expected {} × {} = {}", cells.len(), width, height, total),
        )
        .at("grid.rle"));
    }
    Ok(Grid { width, height, origin_ty, cells })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pcg32;

    fn random_grid(r: &mut Pcg32, w: u32, h: u32) -> Grid {
        let mut g = Grid::new(w, h, -3);
        // Long runs with occasional changes, like real levels, plus some pure noise rows.
        let mut code = 0u8;
        for c in g.cells.iter_mut() {
            if r.below(50) == 0 {
                code = r.below(4) as u8;
            }
            *c = code;
        }
        g
    }

    #[test]
    fn core05_round_trip() {
        let mut r = Pcg32::new(5, 5);
        let sizes = [(1, 1), (7, 3), (64, 64), (513, 17), (4096, 2000)];
        for &(w, h) in &sizes {
            let g = random_grid(&mut r, w, h);
            let enc = g.encode_rle();
            let back = decode_rle(w, h, -3, &enc).unwrap();
            assert_eq!(back, g, "{w}x{h}");
        }
        for _ in 0..200 {
            let w = r.below(300) + 1;
            let h = r.below(60) + 1;
            let mut g = Grid::new(w, h, 0);
            for c in g.cells.iter_mut() {
                *c = r.below(4) as u8;
            }
            assert_eq!(decode_rle(w, h, 0, &g.encode_rle()).unwrap(), g);
        }
    }

    #[test]
    fn core05_rejects_wrong_count() {
        let g = Grid::new(10, 4, 0);
        let enc = g.encode_rle();
        let e = decode_rle(10, 5, 0, &enc).unwrap_err();
        assert_eq!(e.code, "CORE_GRID_SIZE");
        assert_eq!(e.level, crate::Level3::Error);
        // Too many cells is also rejected.
        let e = decode_rle(10, 3, 0, &enc).unwrap_err();
        assert_eq!(e.level, crate::Level3::Error);
        assert!(decode_rle(10, 4, 0, "!!!").is_err());
    }

    #[test]
    fn core05_rejects_huge_run_without_overflow() {
        // A one-cell run followed by a run of u64::MAX: must be an error, not an overflow panic.
        let e = decode_rle(2, 1, 0, "AAEA////////////AQ==").unwrap_err();
        assert_eq!(e.code, "CORE_GRID_CORRUPT");
        assert_eq!(e.level, crate::Level3::Error);
    }
}
