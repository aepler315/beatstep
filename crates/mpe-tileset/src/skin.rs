//! Skinning a generated level with a tileset (10 sec 10, 11 sec 5–7). Collision never changes;
//! only the look does, so changing art changes only this step.

use crate::autotile;
use crate::manifest::{Anchor, Role, Tileset};
use mpe_core::grid::{decode_rle, Grid, EMPTY, HAZARD, ONE_WAY, SOLID};
use mpe_core::{derive_seed, Diag, Diagnostics, Outcome, Pcg32};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Weight of an empty decor cell in the draw; decor tiles default to 100.
pub const EMPTY_WEIGHT: u32 = 900;
pub const MAX_ATTEMPTS: u32 = 4;
/// Most memory, in bytes, the decor solver may use for one section: the example's adjacency
/// tables plus the option sets of the section's cells. A section over it is left plain with
/// `SKIN_FALLBACK` instead of being allocated (a package may hold 65 536 decor tiles).
pub const SOLVER_BUDGET: u64 = 64 << 20;
/// Most work the decor solver may do for one level, in 64-bit words of option sets it reads
/// while narrowing neighbours (about a second). Past it the remaining sections are left plain
/// with `SKIN_FALLBACK`: a package within every memory limit could otherwise ask for some
/// 10^11 word operations before the first tile is drawn (SPEC-NOTES 45s).
pub const SOLVER_WORK: u64 = 1 << 31;

/// The tileset zone for a level zone (11 sec 6): a zone listing the label whose `min_intensity`
/// is the highest not above the section's intensity, ties by name; else `default`; else none.
pub fn pick_zone<'a>(ts: &'a Tileset, label: &str, function: Option<&str>, intensity: i64) -> Option<&'a str> {
    let mut best: Option<(&str, i64)> = None;
    for (name, z) in &ts.zones {
        let hit = z.labels.iter().any(|l| l == label || Some(l.as_str()) == function);
        if hit && z.min_intensity <= intensity && best.is_none_or(|(_, m)| z.min_intensity > m) {
            best = Some((name, z.min_intensity));
        }
    }
    best.map(|b| b.0).or_else(|| ts.zones.get_key_value("default").map(|(k, _)| k.as_str()))
}

fn in_zone(t: &crate::Tile, zone: Option<&str>) -> bool {
    match &t.zone {
        None => true,
        Some(z) => Some(z.as_str()) == zone,
    }
}

/// The tile drawn for a role in a zone: a tile made for that zone first, then a tile for every
/// zone, in manifest order. Only tiles with an atlas image to draw from count.
pub fn role_tile<'a>(ts: &'a Tileset, role: Role, zone: Option<&str>) -> Option<&'a crate::Tile> {
    let usable = |t: &&crate::Tile| t.role == role && ts.drawable(t);
    ts.tiles
        .iter()
        .filter(usable)
        .find(|t| t.zone.is_some() && t.zone.as_deref() == zone)
        .or_else(|| ts.tiles.iter().filter(usable).find(|t| t.zone.is_none()))
}

struct Palette {
    keys: Vec<String>,
    index: BTreeMap<String, u32>,
}

impl Palette {
    fn new() -> Self {
        Palette { keys: vec![String::new()], index: BTreeMap::new() }
    }
    fn id(&mut self, key: &str) -> u32 {
        if let Some(&i) = self.index.get(key) {
            return i;
        }
        let i = self.keys.len() as u32;
        self.keys.push(key.to_string());
        self.index.insert(key.to_string(), i);
        i
    }
}

/// `"index*count,…"` runs over a row-major layer.
pub fn rle(cells: &[u32]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < cells.len() {
        let v = cells[i];
        let mut j = i + 1;
        while j < cells.len() && cells[j] == v {
            j += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&format!("{v}*{}", j - i));
        i = j;
    }
    out
}

pub fn unrle(s: &str) -> Option<Vec<u32>> {
    let mut v = Vec::new();
    for run in s.split(',').filter(|r| !r.is_empty()) {
        let (a, b) = run.split_once('*')?;
        let (x, n): (u32, usize) = (a.parse().ok()?, b.parse().ok()?);
        v.extend(std::iter::repeat_n(x, n));
    }
    Some(v)
}

/// Decor adjacency over states `0 = empty, 1..=k = decor tiles` (11 sec 7).
struct Rules {
    k: usize,
    words: usize,
    /// right[a]: states allowed right of a; left[b]: allowed left of b; up[a]: allowed above a;
    /// down[b]: allowed below b. Empty when `all` (no example: anything may sit next to anything).
    right: Vec<Vec<u64>>,
    left: Vec<Vec<u64>>,
    up: Vec<Vec<u64>>,
    down: Vec<Vec<u64>>,
    all: bool,
}

fn bits(words: usize) -> Vec<u64> {
    vec![0; words]
}
fn set(b: &mut [u64], i: usize) {
    b[i / 64] |= 1 << (i % 64);
}
fn count(b: &[u64]) -> u32 {
    b.iter().map(|w| w.count_ones()).sum()
}
fn ones(b: &[u64]) -> impl Iterator<Item = usize> + '_ {
    b.iter().enumerate().flat_map(|(wi, &w)| (0..64).filter(move |i| w >> i & 1 == 1).map(move |i| wi * 64 + i))
}

/// Bytes of one option set (a heap block of `words` u64s plus the `Option<Vec>` around it).
fn set_bytes(words: usize) -> u64 {
    words as u64 * 8 + 32
}

impl Rules {
    /// Bytes [`Rules::new`] allocates for `k` decor tiles: four `(k + 1)²`-bit tables with an
    /// example, nothing without one.
    fn table_bytes(ts: &Tileset, k: usize) -> u64 {
        let n = k as u64 + 1;
        if ts.decor_example.is_none() {
            0
        } else {
            4 * n * set_bytes(n.div_ceil(64) as usize)
        }
    }

    fn new(ts: &Tileset, decor: &[usize]) -> Rules {
        let k = decor.len();
        let n = k + 1;
        let words = n.div_ceil(64);
        let state_of: BTreeMap<&str, usize> =
            decor.iter().enumerate().map(|(i, &t)| (ts.tiles[t].key.as_str(), i + 1)).collect();
        let Some(ex) = &ts.decor_example else {
            return Rules {
                k,
                words,
                right: Vec::new(),
                left: Vec::new(),
                up: Vec::new(),
                down: Vec::new(),
                all: true,
            };
        };
        let (mut right, mut left, mut up, mut down) =
            (vec![bits(words); n], vec![bits(words); n], vec![bits(words); n], vec![bits(words); n]);
        // Keys that are not decor (collision tiles drawn in the example) take no part.
        let st = |key: &str| if key.is_empty() { Some(0) } else { state_of.get(key).copied() };
        for y in 0..ex.height {
            for x in 0..ex.width {
                let Some(a) = st(&ex.cells[y * ex.width + x]) else { continue };
                if x + 1 < ex.width {
                    if let Some(b) = st(&ex.cells[y * ex.width + x + 1]) {
                        set(&mut right[a], b);
                        set(&mut left[b], a);
                    }
                }
                if y + 1 < ex.height {
                    if let Some(b) = st(&ex.cells[(y + 1) * ex.width + x]) {
                        set(&mut up[a], b);
                        set(&mut down[b], a);
                    }
                }
            }
        }
        Rules { k, words, right, left, up, down, all: false }
    }
}

struct Solve<'a> {
    g: &'a Grid,
    r: &'a Rules,
    weights: &'a [u32],
    tx0: i64,
    tx1: i64,
    /// Domain per (col − tx0, row), or `None` for a collision cell.
    dom: Vec<Option<Vec<u64>>>,
    /// Work left in the level's `SOLVER_WORK`; `propagate` fails once it runs out.
    work: u64,
}

impl Solve<'_> {
    fn h(&self) -> i64 {
        self.g.height as i64
    }
    fn idx(&self, col: i64, row: i64) -> Option<usize> {
        if col < self.tx0 || col >= self.tx1 || row < 0 || row >= self.h() {
            None
        } else {
            Some(((col - self.tx0) * self.h() + row) as usize)
        }
    }

    /// Narrows the neighbours of the queued cells to what they allow, returning each changed
    /// cell with its old option count; `Err` on a contradiction.
    fn propagate(&mut self, mut q: VecDeque<usize>) -> Result<Vec<(usize, u32)>, ()> {
        let mut changed = Vec::new();
        if self.r.all {
            return Ok(changed);
        }
        let h = self.h();
        while let Some(i) = q.pop_front() {
            let col = self.tx0 + i as i64 / h;
            let row = i as i64 % h;
            let Some(d) = self.dom[i].clone() else { continue };
            let words = self.r.words as u64;
            let cost = (u64::from(count(&d)) + 1).saturating_mul(words);
            for (dc, dr) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let Some(j) = self.idx(col + dc, row + dr) else { continue };
                let Some(nd) = self.dom[j].as_ref() else { continue };
                if self.work < cost {
                    self.work = 0;
                    return Err(());
                }
                self.work -= cost;
                let mut support = bits(self.r.words);
                for a in ones(&d) {
                    let s = match (dc, dr) {
                        (1, 0) => &self.r.right[a],
                        (-1, 0) => &self.r.left[a],
                        (0, 1) => &self.r.up[a],
                        _ => &self.r.down[a],
                    };
                    for (w, x) in support.iter_mut().zip(s) {
                        *w |= x;
                    }
                }
                let new: Vec<u64> = nd.iter().zip(&support).map(|(a, b)| a & b).collect();
                if &new != nd {
                    if count(&new) == 0 {
                        return Err(());
                    }
                    changed.push((j, count(nd)));
                    self.dom[j] = Some(new);
                    q.push_back(j);
                }
            }
        }
        Ok(changed)
    }

    fn run(&mut self, rng: &mut Pcg32) -> Result<(), ()> {
        let n = self.dom.len();
        let mut q: VecDeque<usize> = (0..n).filter(|&i| self.dom[i].is_some()).collect();
        self.propagate(q.clone())?;
        let mut open: BTreeSet<(u32, usize)> = BTreeSet::new();
        let mut size = vec![0u32; n];
        for (i, (d, sz)) in self.dom.iter().zip(size.iter_mut()).enumerate() {
            if let Some(d) = d {
                *sz = count(d);
                if *sz > 1 {
                    open.insert((*sz, i));
                }
            }
        }
        while let Some((_, i)) = open.pop_first() {
            let d = self.dom[i].clone().unwrap();
            let opts: Vec<usize> = ones(&d).collect();
            let w: Vec<u32> = opts.iter().map(|&s| self.weights[s]).collect();
            let pick = if w.iter().any(|&x| x > 0) { opts[rng.weighted(&w)] } else { opts[0] };
            let mut one = bits(self.r.words);
            set(&mut one, pick);
            self.dom[i] = Some(one);
            size[i] = 1;
            q.clear();
            q.push_back(i);
            if self.r.all {
                continue;
            }
            // Re-propagate and refresh the sizes of cells that changed.
            for (j, _) in self.propagate(q.clone())? {
                let c = count(self.dom[j].as_ref().unwrap());
                if c != size[j] {
                    open.remove(&(size[j], j));
                    size[j] = c;
                    if c > 1 {
                        open.insert((c, j));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Skins a level (a `mpe.level/1` value) with a tileset.
pub fn skin(level: &Value, ts: &Tileset) -> Outcome<Value> {
    let mut diags = Diagnostics::new();
    let gv = &level["grid"];
    let (Some(w), Some(h), Some(o), Some(rle_s)) =
        (gv["width"].as_u64(), gv["height"].as_u64(), gv["origin_ty"].as_i64(), gv["rle"].as_str())
    else {
        return Outcome::fail(vec![Diag::error("SKIN_BAD_LEVEL", "level has no grid")]);
    };
    // Checked before narrowing: a width of 2^32 + 1 would otherwise decode as a 1-wide grid
    // while everything below sized itself from the JSON value.
    let (Ok(w), Ok(h), Ok(o)) = (u32::try_from(w), u32::try_from(h), i32::try_from(o)) else {
        return Outcome::fail(vec![Diag::error("SKIN_BAD_LEVEL", "grid width, height or origin_ty is out of range")]);
    };
    // Skinning holds about 9 bytes a cell (the grid and two u32 layers): refuse an imported grid
    // past the level cell budget before decoding it (SPEC-NOTES 34h, 45j).
    let cells = u64::from(w) * u64::from(h);
    if cells > mpe_core::grid::MAX_LEVEL_CELLS {
        return Outcome::fail(vec![Diag::error(
            "SKIN_TOO_LARGE",
            format!("grid has {cells} cells (limit {})", mpe_core::grid::MAX_LEVEL_CELLS),
        )]);
    }
    let g = match decode_rle(w, h, o, rle_s) {
        Ok(g) => g,
        Err(d) => return Outcome::fail(vec![d]),
    };
    let level_key = level["level_key"].as_str().unwrap_or("");
    // Decor seeds hash the key's bytes (`derive_seed`), which needs hex of even length: an
    // imported key that is not would panic there (SPEC-NOTES 45u).
    let hex = mpe_core::strip_id_prefix(level_key);
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Outcome::fail(vec![Diag::error("SKIN_BAD_LEVEL", "level_key is not a hexadecimal id")]);
    }
    // From here on every size comes from the validated grid (at most 2^31 cells).
    let (w, h, o) = (u64::from(g.width), u64::from(g.height), i64::from(g.origin_ty));
    let (wi, hi) = (w as i64, h as i64);
    let mut pal = Palette::new();
    let mut collision = vec![0u32; (w * h) as usize];
    let mut decor = vec![0u32; (w * h) as usize];

    // Zones: every column belongs to the level zone covering it, or none.
    let lz: Vec<Value> = level["zones"].as_array().cloned().unwrap_or_default();
    let mut zone_of_col: Vec<Option<usize>> = vec![None; w as usize];
    let mut zinfo = Vec::new();
    for (zi, z) in lz.iter().enumerate() {
        let label = z["label"].as_str().unwrap_or("");
        let inten = z["intensity"].as_i64().unwrap_or(0);
        let name = pick_zone(ts, label, z["function"].as_str(), inten).map(String::from);
        let tx0 = z["tx0"].as_i64().unwrap_or(0).clamp(0, wi);
        let tx1 = z["tx1"].as_i64().unwrap_or(0).clamp(tx0, wi);
        for c in tx0..tx1 {
            zone_of_col[c as usize] = Some(zi);
        }
        let zd = name.as_ref().and_then(|n| ts.zones.get(n));
        zinfo.push(json!({
            "section": z["section"],
            "tx0": tx0,
            "tx1": tx1,
            "zone": name,
            "background": zd.and_then(|z| z.background.clone()),
            "tint": zd.and_then(|z| z.tint.clone()),
        }));
    }
    let zname = |col: i64| -> Option<String> {
        zone_of_col[col as usize].and_then(|zi| zinfo[zi]["zone"].as_str().map(String::from))
    };

    // 1. Collision variants by neighbour mask. The art depends only on the cell's level zone,
    // role and mask, and finding a tile walks the tile list, so each choice is made once and
    // kept: per cell it cost a full scan of a large package for every collision cell.
    let mut base_of: BTreeMap<(Option<usize>, Role), Option<&crate::Tile>> = BTreeMap::new();
    let mut chosen: BTreeMap<(Option<usize>, Role, u32), u32> = BTreeMap::new();
    for row in 0..hi {
        let ty = o + row;
        for col in 0..wi {
            let code = g.get(col, ty);
            let role = match code {
                SOLID => Role::Solid,
                ONE_WAY => Role::Oneway,
                HAZARD => Role::Hazard,
                _ => continue,
            };
            let zi = zone_of_col[col as usize];
            let base = *base_of.entry((zi, role)).or_insert_with(|| role_tile(ts, role, zname(col).as_deref()));
            let Some(base) = base else { continue };
            let id = match base.autotile.as_ref().and_then(|g| ts.autotile.get(g)) {
                Some(grp) => {
                    let m = autotile::mask(&g, col, ty, grp.mode);
                    *chosen.entry((zi, role, m)).or_insert_with(|| {
                        // A variant with no frames or atlas image counts as missing, and so does
                        // one made for another zone: zoned tiles appear only in their zone (11 sec 6).
                        let z = zname(col);
                        let ok = |k: &&String| ts.tile(k).is_some_and(|t| ts.drawable(t) && in_zone(t, z.as_deref()));
                        let key =
                            grp.map.get(&m).filter(ok).or_else(|| grp.map.get(&0).filter(ok)).unwrap_or(&base.key);
                        pal.id(key)
                    })
                }
                None => *chosen.entry((zi, role, u32::MAX)).or_insert_with(|| pal.id(&base.key)),
            };
            collision[(row * wi + col) as usize] = id;
        }
    }

    // 2. Decor by Wave Function Collapse, one level zone at a time, left to right.
    let decor_tiles: Vec<usize> = (0..ts.tiles.len()).filter(|&i| ts.tiles[i].role == Role::Decor).collect();
    let tables = Rules::table_bytes(ts, decor_tiles.len());
    if !decor_tiles.is_empty() && tables > SOLVER_BUDGET {
        diags.push(Diag::warning(
            "SKIN_FALLBACK",
            format!(
                "decor adjacency for {} decor tiles needs {tables} bytes (budget {SOLVER_BUDGET}); decor left plain",
                decor_tiles.len()
            ),
        ));
    } else if !decor_tiles.is_empty() {
        let rules = Rules::new(ts, &decor_tiles);
        let mut ranges: Vec<(i64, i64, usize, Option<String>)> = zinfo
            .iter()
            .enumerate()
            .map(|(i, z)| {
                (z["tx0"].as_i64().unwrap(), z["tx1"].as_i64().unwrap(), i, z["zone"].as_str().map(String::from))
            })
            .filter(|r| r.1 > r.0)
            .collect();
        // Columns outside every level zone form one more range at the end.
        if ranges.is_empty() {
            ranges.push((0, wi, 0, None));
        }
        let mut prev: Option<Vec<usize>> = None; // solved states of the previous range's last column
        let mut work = SOLVER_WORK;
        for (tx0, tx1, si, zone) in ranges {
            let mut weights = vec![EMPTY_WEIGHT; rules.k + 1];
            for (s, &t) in decor_tiles.iter().enumerate() {
                weights[s + 1] = ts.tiles[t].weight;
            }
            let fits = |s: usize, col: i64, row: i64| -> bool {
                if s == 0 {
                    return true;
                }
                let t = &ts.tiles[decor_tiles[s - 1]];
                if !in_zone(t, zone.as_deref()) || !ts.drawable(t) {
                    return false;
                }
                let ty = o + row;
                match t.anchor {
                    Anchor::OnGround => matches!(g.get(col, ty - 1), SOLID | ONE_WAY),
                    Anchor::UnderCeiling => g.get(col, ty + 1) == SOLID,
                    Anchor::Background | Anchor::Any => true,
                }
            };
            // Two copies of the section's option sets live at once: the start and an attempt.
            let cells = (tx1 - tx0) as u64 * hi as u64;
            let need = tables.saturating_add(cells.saturating_mul(2 * set_bytes(rules.words)));
            let mut failure = None;
            let mut start: Vec<Option<Vec<u64>>> = Vec::new();
            if need > SOLVER_BUDGET {
                failure = Some(format!("needs {need} bytes for the decor solver (budget {SOLVER_BUDGET})"));
            } else {
                'build: for col in tx0..tx1 {
                    for row in 0..hi {
                        if g.get(col, o + row) != EMPTY {
                            start.push(None);
                            continue;
                        }
                        let mut d = bits(rules.words);
                        for s in 0..=rules.k {
                            if fits(s, col, row) {
                                set(&mut d, s);
                            }
                        }
                        // The previous range's last column constrains this one's first. Nothing
                        // fitting there is a contradiction no attempt can undo (the start is the
                        // same for every attempt).
                        if let (Some(p), true) = (&prev, col == tx0 && !rules.all) {
                            if p[row as usize] != usize::MAX {
                                for (x, y) in d.iter_mut().zip(&rules.right[p[row as usize]]) {
                                    *x &= y;
                                }
                                if count(&d) == 0 {
                                    failure = Some(format!(
                                        "cannot follow the decor of the previous section's last column (row {row})"
                                    ));
                                    break 'build;
                                }
                            }
                        }
                        start.push(Some(d));
                    }
                }
            }
            let mut solved = None;
            if failure.is_none() && work == 0 {
                failure = Some(format!("comes after the level used the decor solver's work budget ({SOLVER_WORK})"));
            }
            if failure.is_none() {
                for attempt in 0..MAX_ATTEMPTS {
                    let mut sv = Solve { g: &g, r: &rules, weights: &weights, tx0, tx1, dom: start.clone(), work };
                    let stream = si as u32 + 65_536 * attempt;
                    let mut rng = Pcg32::from_seed(derive_seed(level_key, "gen/skin", stream));
                    let ok = sv.run(&mut rng).is_ok();
                    work = sv.work;
                    if ok {
                        solved = Some(sv.dom);
                        break;
                    }
                    if work == 0 {
                        failure = Some(format!("needs more work than the decor solver's budget ({SOLVER_WORK})"));
                        break;
                    }
                }
                if solved.is_none() && failure.is_none() {
                    failure = Some(format!("found no arrangement after {MAX_ATTEMPTS} tries"));
                }
            }
            drop(start);
            let mut last = vec![usize::MAX; hi as usize];
            match solved {
                Some(dom) => {
                    for (i, d) in dom.iter().enumerate() {
                        let Some(d) = d else { continue };
                        let col = tx0 + i as i64 / hi;
                        let row = i as i64 % hi;
                        let s = ones(d).next().unwrap_or(0);
                        if col == tx1 - 1 {
                            last[row as usize] = s;
                        }
                        if s > 0 {
                            decor[(row * wi + col) as usize] = pal.id(&ts.tiles[decor_tiles[s - 1]].key);
                        }
                    }
                }
                None => {
                    let why = failure.unwrap_or_default();
                    diags.push(Diag::warning(
                        "SKIN_FALLBACK",
                        format!("decor for columns {tx0}..{tx1} {why}; left plain"),
                    ));
                    for (row, l) in last.iter_mut().enumerate() {
                        if g.get(tx1 - 1, o + row as i64) == EMPTY {
                            *l = 0;
                        }
                    }
                }
            }
            prev = Some(last);
        }
    }

    let sprite = |r: Role| role_tile(ts, r, None).map(|t| t.key.clone());
    let out = json!({
        "schema": "mpe.skin/1",
        "level_key": level_key,
        "package_sha256": ts.package_sha256,
        "rules_id": ts.rules_id,
        "width": w,
        "height": h,
        "origin_ty": o,
        "zones": zinfo,
        "palette": pal.keys,
        "collision": rle(&collision),
        "decor": rle(&decor),
        "sprites": {
            "player": sprite(Role::Player),
            "goal": sprite(Role::Goal),
            "checkpoint": sprite(Role::Checkpoint),
            "collectible": sprite(Role::Collectible),
        },
        "diagnostics": diags,
    });
    Outcome::ok(out, diags)
}

/// Loads the package `bytes` and skins `level` with it (the CLI's `skin`, the wasm `skin_level`).
/// Solid, one-way and hazard roles the package has no art for first take the tiles of the
/// package `default_bytes`, the default tileset (11 sec 8, SPEC-NOTES 45d); when that does not
/// load, nothing is filled. The diagnostics are the load's, then the skin's.
pub fn skin_package(level: &Value, bytes: &[u8], default_bytes: &[u8]) -> Outcome<Value> {
    let r = crate::load(bytes);
    let mut diags = r.diags;
    let Some(mut ts) = r.value else {
        return Outcome { value: None, diags };
    };
    if let Some(base) = crate::load(default_bytes).value {
        ts.fill_missing_roles(&base);
    }
    let s = skin(level, &ts);
    diags.extend(s.diags);
    Outcome { value: s.value, diags }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{encode, Image};
    use crate::manifest::{DecorExample, MAX_TILES};
    use mpe_core::grid::Grid;
    use std::sync::OnceLock;

    /// A package with the most tiles 11 sec 8.1 allows, every one of them decor, and no example.
    /// Loaded once: loading 65 536 tiles takes a while.
    fn many_decor() -> &'static Tileset {
        static TS: OnceLock<Tileset> = OnceLock::new();
        TS.get_or_init(|| {
            let tiles: Vec<Value> = (0..MAX_TILES)
                .map(|i| json!({"key": format!("d{i}"), "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16]}))
                .collect();
            let m = json!({"schema": "mpe.tileset/1", "id": "many", "name": "Many", "license": "CC0-1.0",
                           "tile_px": 16, "atlases": [{"file": "a.png"}], "tiles": tiles});
            let mj = serde_json::to_vec(&m).unwrap();
            let png = encode(&Image { width: 16, height: 16, rgba: vec![255; 16 * 16 * 4] });
            let ts = crate::load(&crate::zip::write(&[("tileset.json", &mj), ("a.png", &png)], true)).value.unwrap();
            assert_eq!(ts.tiles.len(), MAX_TILES);
            ts
        })
    }

    fn open_level(w: u32, h: u32) -> Value {
        let g = Grid::new(w, h, 0);
        json!({"schema": "mpe.level/1", "level_key": "sha256:00",
               "grid": {"width": w, "height": h, "origin_ty": 0, "rle": g.encode_rle()}, "zones": []})
    }

    fn fallbacks(r: &Outcome<Value>) -> Vec<String> {
        r.diags.iter().filter(|d| d.code == "SKIN_FALLBACK").map(|d| d.message.clone()).collect()
    }

    fn decor_cells(r: &Outcome<Value>) -> Vec<u32> {
        unrle(r.value.as_ref().unwrap()["decor"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn unrestricted_adjacency_allocates_no_tables() {
        let ts = many_decor();
        let decor: Vec<usize> = (0..ts.tiles.len()).collect();
        assert_eq!(Rules::table_bytes(ts, decor.len()), 0);
        let r = Rules::new(ts, &decor);
        assert!(r.all);
        assert!(r.right.is_empty() && r.left.is_empty() && r.up.is_empty() && r.down.is_empty());
        // A small level still gets its decor.
        let out = skin(&open_level(8, 5), ts);
        assert!(fallbacks(&out).is_empty(), "{:?}", out.diags);
        assert!(decor_cells(&out).iter().any(|&k| k != 0));
        // A section whose option sets would pass the budget falls back instead of allocating.
        let out = skin(&open_level(200, 30), ts);
        let fb = fallbacks(&out);
        assert!(fb.len() == 1 && fb[0].contains("budget"), "{fb:?}");
        assert!(decor_cells(&out).iter().all(|&k| k == 0));
    }

    #[test]
    fn example_tables_over_budget_fall_back_before_allocating() {
        let mut ts = many_decor().clone();
        let cells = ["d0", "d0", "", ""].map(String::from).to_vec();
        ts.decor_example = Some(DecorExample { width: 2, height: 2, cells });
        assert!(Rules::table_bytes(&ts, MAX_TILES) > SOLVER_BUDGET);
        let out = skin(&open_level(8, 5), &ts);
        let fb = fallbacks(&out);
        assert!(fb.len() == 1 && fb[0].contains("budget"), "{fb:?}");
        assert!(decor_cells(&out).iter().all(|&k| k == 0));
    }
    #[test]
    fn dense_adjacency_stops_at_the_work_budget() {
        // 8 192 decor tiles and an example that puts every key next to every other within the
        // memory budget: narrowing a 150 by 100 open section reads 129-word rows for each of
        // 8 193 states at each neighbour, some 10^11 word operations. The solver stops at
        // `SOLVER_WORK` and leaves the decor plain (SPEC-NOTES 45s).
        let mut ts = many_decor().clone();
        ts.tiles.truncate(8192);
        let cells: Vec<String> =
            (0..256 * 65).map(|i| if i % 8193 == 8192 { String::new() } else { format!("d{}", i % 8193) }).collect();
        ts.decor_example = Some(DecorExample { width: 256, height: 65, cells });
        let decor: Vec<usize> = (0..ts.tiles.len()).collect();
        assert!(Rules::table_bytes(&ts, decor.len()) <= SOLVER_BUDGET);
        let t = std::time::Instant::now();
        let out = skin(&open_level(150, 100), &ts);
        let took = t.elapsed();
        let fb = fallbacks(&out);
        assert!(!fb.is_empty() && fb.iter().all(|m| m.contains("work")), "{fb:?}");
        assert!(decor_cells(&out).iter().all(|&k| k == 0));
        assert!(took.as_secs() < 20, "skinning took {took:?}");
    }
}
