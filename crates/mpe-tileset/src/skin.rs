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
/// zone, in manifest order.
pub fn role_tile<'a>(ts: &'a Tileset, role: Role, zone: Option<&str>) -> Option<&'a crate::Tile> {
    let usable = |t: &&crate::Tile| t.role == role && !t.frames.is_empty();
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
    /// down[b]: allowed below b.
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

impl Rules {
    fn new(ts: &Tileset, decor: &[usize]) -> Rules {
        let k = decor.len();
        let n = k + 1;
        let words = n.div_ceil(64);
        let state_of: BTreeMap<&str, usize> =
            decor.iter().enumerate().map(|(i, &t)| (ts.tiles[t].key.as_str(), i + 1)).collect();
        let Some(ex) = &ts.decor_example else {
            let mut full = bits(words);
            (0..n).for_each(|i| set(&mut full, i));
            let v = vec![full; n];
            return Rules { k, words, right: v.clone(), left: v.clone(), up: v.clone(), down: v, all: true };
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
            for (dc, dr) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let Some(j) = self.idx(col + dc, row + dr) else { continue };
                let Some(nd) = self.dom[j].as_ref() else { continue };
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
    let g = match decode_rle(w as u32, h as u32, o as i32, rle_s) {
        Ok(g) => g,
        Err(d) => return Outcome::fail(vec![d]),
    };
    let level_key = level["level_key"].as_str().unwrap_or("");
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

    // 1. Collision variants by neighbour mask.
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
            let z = zname(col);
            let Some(base) = role_tile(ts, role, z.as_deref()) else { continue };
            let key = match base.autotile.as_ref().and_then(|g| ts.autotile.get(g)) {
                Some(grp) => {
                    let m = autotile::mask(&g, col, ty, grp.mode);
                    grp.map.get(&m).or_else(|| grp.map.get(&0)).cloned().unwrap_or_else(|| base.key.clone())
                }
                None => base.key.clone(),
            };
            collision[(row * wi + col) as usize] = pal.id(&key);
        }
    }

    // 2. Decor by Wave Function Collapse, one level zone at a time, left to right.
    let decor_tiles: Vec<usize> = (0..ts.tiles.len()).filter(|&i| ts.tiles[i].role == Role::Decor).collect();
    if !decor_tiles.is_empty() {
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
                if !in_zone(t, zone.as_deref()) || t.frames.is_empty() {
                    return false;
                }
                let ty = o + row;
                match t.anchor {
                    Anchor::OnGround => matches!(g.get(col, ty - 1), SOLID | ONE_WAY),
                    Anchor::UnderCeiling => g.get(col, ty + 1) == SOLID,
                    Anchor::Background | Anchor::Any => true,
                }
            };
            let mut solved = None;
            for attempt in 0..MAX_ATTEMPTS {
                let mut sv = Solve { g: &g, r: &rules, weights: &weights, tx0, tx1, dom: Vec::new() };
                for col in tx0..tx1 {
                    for row in 0..hi {
                        if g.get(col, o + row) != EMPTY {
                            sv.dom.push(None);
                            continue;
                        }
                        let mut d = bits(rules.words);
                        for s in 0..=rules.k {
                            if fits(s, col, row) {
                                set(&mut d, s);
                            }
                        }
                        // The previous range's last column constrains this one's first.
                        if let (Some(p), true) = (&prev, col == tx0 && !rules.all) {
                            if p[row as usize] != usize::MAX {
                                for (x, y) in d.iter_mut().zip(&rules.right[p[row as usize]]) {
                                    *x &= y;
                                }
                                if count(&d) == 0 {
                                    set(&mut d, 0);
                                }
                            }
                        }
                        sv.dom.push(Some(d));
                    }
                }
                let stream = si as u32 + 65_536 * attempt;
                let mut rng = Pcg32::from_seed(derive_seed(level_key, "gen/skin", stream));
                if sv.run(&mut rng).is_ok() {
                    solved = Some(sv.dom);
                    break;
                }
            }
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
                    diags.push(Diag::warning(
                        "SKIN_FALLBACK",
                        format!("decor for columns {tx0}..{tx1} found no arrangement after {MAX_ATTEMPTS} tries; left plain"),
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
