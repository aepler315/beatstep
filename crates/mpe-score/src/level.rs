//! The parts of a generated level (`mpe.level/1`) that playing and judging need, plus the
//! golden path re-simulated from the level's own actions.

use crate::loopmap::LoopMap;
use mpe_core::grid::{decode_rle, Grid, MAX_LEVEL_CELLS};
use mpe_core::time::{sample_to_tick, sample_to_us};
use mpe_gen::config::GridKind;
use mpe_gen::plan::Song;
use mpe_physics::{step, Body, GridWorld, Input, PhysicsProfile, U};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Action {
    pub tick: i64,
    pub hold: i64,
    pub early: i64,
    pub late: i64,
    pub land_tick: i64,
    pub section: usize,
    /// The action's `beat_index`, kept at full width: it is only reported, and `usize` would
    /// keep 2^32 + 1 on 64-bit targets but wrap it to 1 on wasm32 (SPEC-NOTES 57ae).
    pub beat: u64,
    pub jump: bool,
    /// Judged: a jump outside free play (12 sec 3).
    pub judged: bool,
}

#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub tx: i64,
    pub ty: i64,
    pub sample: i64,
    pub tick: i64,
}

/// Grid divisor per section: 1 beats, 2 half beats, 4 quarter beats.
#[derive(Debug, Clone)]
pub struct Level {
    pub level_key: String,
    pub grid: Grid,
    pub spawn: (i64, i64),
    pub goal: (i64, i64),
    pub start_tick: i64,
    pub actions: Vec<Action>,
    pub checkpoints: Vec<Checkpoint>,
    pub section_div: Vec<i64>,
    pub section_free: Vec<bool>,
}

fn int(v: &Value, k: &str) -> Result<i64, String> {
    v[k].as_i64().ok_or_else(|| format!("level: missing integer {k}"))
}

/// The largest tick, or tick span, an imported level may name: the 3-hour song limit plus the
/// golden path's 600 s tail. Past it, `land_tick + tail` or `tick + hold` could overflow, and
/// the golden trace would hold a body for every tick up to it (SPEC-NOTES 57j).
pub const MAX_LEVEL_TICK: i64 = (3 * 3600 + 600) * mpe_core::TICK_HZ;

/// `n` when it is a time within `±MAX_LEVEL_TICK` (`span`: a length, `0..=MAX_LEVEL_TICK`).
fn ticks(n: i64, what: &str, span: bool) -> Result<i64, String> {
    let lo = if span { 0 } else { -MAX_LEVEL_TICK };
    if (lo..=MAX_LEVEL_TICK).contains(&n) {
        Ok(n)
    } else {
        Err(format!("level: {what} {n} is out of range"))
    }
}

/// The farthest tile coordinate an imported level may name. Tile coordinates are multiplied by
/// `U` (2^16) to make positions, so past this `goal.tx * U` overflowed (SPEC-NOTES 57n).
pub const MAX_LEVEL_TILE: i64 = 1 << 31;

/// `n` when it is a tile coordinate within `±MAX_LEVEL_TILE`.
fn tile(n: i64, what: &str) -> Result<i64, String> {
    if (-MAX_LEVEL_TILE..=MAX_LEVEL_TILE).contains(&n) {
        Ok(n)
    } else {
        Err(format!("level: {what} {n} is out of range"))
    }
}

/// `n` when it is a position (in `U` units) within `±MAX_LEVEL_TILE` tiles.
fn position(n: i64, what: &str) -> Result<i64, String> {
    if (-MAX_LEVEL_TILE * U..=MAX_LEVEL_TILE * U).contains(&n) {
        Ok(n)
    } else {
        Err(format!("level: {what} {n} is out of range"))
    }
}

impl Level {
    pub fn from_json(v: &Value) -> Result<Level, String> {
        let g = &v["grid"];
        let w = g["width"].as_u64().ok_or("level: grid.width")?;
        let h = g["height"].as_u64().ok_or("level: grid.height")?;
        let o = g["origin_ty"].as_i64().ok_or("level: grid.origin_ty")?;
        // Checked before narrowing, and against the level cell budget before decoding: a small
        // RLE can describe billions of empty cells (SPEC-NOTES 34h, 57g).
        let (Ok(w), Ok(h), Ok(o)) = (u32::try_from(w), u32::try_from(h), i32::try_from(o)) else {
            return Err("level: grid width, height or origin_ty is out of range".into());
        };
        let cells = u64::from(w) * u64::from(h);
        if cells > MAX_LEVEL_CELLS {
            return Err(format!("level: grid has {cells} cells (limit {MAX_LEVEL_CELLS})"));
        }
        let grid = decode_rle(w, h, o, g["rle"].as_str().ok_or("level: grid.rle")?).map_err(|d| d.message)?;
        let empty = Vec::new();
        let zones = v["zones"].as_array().unwrap_or(&empty);
        // Every section has a zone, so a section index past the zone count names none.
        // Compared while still u64, before narrowing or adding one: `u64::MAX + 1` overflowed and
        // `as usize` wraps on wasm32 (SPEC-NOTES 57h).
        let max_sec = zones.iter().filter_map(|z| z["section"].as_u64()).max();
        if let Some(m) = max_sec.filter(|&m| m >= zones.len() as u64) {
            return Err(format!("level: zone section {m} is past the number of zones"));
        }
        let n_sec = max_sec.map(|m| m as usize + 1).unwrap_or(0);
        // A section is free play only when every zone of it is: a judged section with a free
        // region inside gets a free zone of its own (SPEC-NOTES 34c), whose actions carry no
        // `subdivision` and so go unjudged below, while the rest of the section stays judged.
        let mut section_free = vec![true; n_sec];
        let mut intensity = vec![0i64; n_sec];
        for z in zones {
            if let Some(s) = z["section"].as_u64() {
                section_free[s as usize] &= z["free_play"].as_bool().unwrap_or(false);
                intensity[s as usize] = z["intensity"].as_i64().unwrap_or(0);
            }
        }
        let mut actions = Vec::new();
        for a in v["actions"].as_array().unwrap_or(&empty) {
            let jump = a["kind"].as_str() == Some("jump");
            // The grid search walks every subdivision of a beat, so an imported 10^9 would hang
            // scoring: only the schema's 1 to 4 are taken (SPEC-NOTES 57i).
            if let Some(sub) = a.get("subdivision") {
                if !sub.as_i64().is_some_and(|d| (1..=4).contains(&d)) {
                    return Err(format!("level: action subdivision {sub} is not 1 to 4"));
                }
            }
            // Compared with the number of sections at full width before narrowing, so 2^32 + 1 is
            // refused on every target alike, not taken with defaults natively and refused on
            // wasm32 only (SPEC-NOTES 57am).
            let sec = int(a, "section")?;
            let section = match usize::try_from(sec) {
                Ok(s) if (sec as u64) < n_sec as u64 => s,
                _ => return Err(format!("level: action section {sec} is out of range")),
            };
            let free = section_free.get(section).copied().unwrap_or(false) || a.get("subdivision").is_none();
            actions.push(Action {
                tick: ticks(int(a, "tick")?, "action tick", false)?,
                hold: ticks(a["hold_ticks"].as_i64().unwrap_or(0), "action hold_ticks", true)?,
                early: ticks(a["window_early_ticks"].as_i64().unwrap_or(0), "action window_early_ticks", true)?,
                late: ticks(a["window_late_ticks"].as_i64().unwrap_or(0), "action window_late_ticks", true)?,
                land_tick: ticks(int(a, "land_tick")?, "action land_tick", false)?,
                section,
                beat: a["beat_index"].as_u64().unwrap_or(0),
                jump,
                judged: jump && !free,
            });
        }
        // The section's action grid (10 sec 3.1), raised to the finest subdivision its actions use.
        let diff = mpe_gen::difficulty(v["inputs"]["params"]["difficulty"].as_u64().unwrap_or(3) as u8);
        let mut section_div: Vec<i64> = intensity
            .iter()
            .map(|&i| match diff.grid {
                GridKind::BeatsThinned | GridKind::Beats => 1,
                GridKind::BeatsHalfWhenIntense => {
                    if i >= 700 {
                        2
                    } else {
                        1
                    }
                }
                GridKind::Half | GridKind::HalfQuarterOnsets => 2,
            })
            .collect();
        for a in v["actions"].as_array().unwrap_or(&empty) {
            if let (Some(s), Some(sub)) = (a["section"].as_u64(), a["subdivision"].as_i64()) {
                if let Some(d) = section_div.get_mut(s as usize) {
                    *d = (*d).max(sub);
                }
            }
        }
        let checkpoints = v["checkpoints"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .map(|c| {
                let sample = int(c, "sample")?;
                let tick = ticks(sample_to_tick(sample), "checkpoint sample", false)?;
                Ok(Checkpoint {
                    tx: tile(int(c, "tx")?, "checkpoint tx")?,
                    ty: tile(int(c, "ty")?, "checkpoint ty")?,
                    sample,
                    tick,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Level {
            level_key: v["level_key"].as_str().unwrap_or("").to_string(),
            grid,
            spawn: (position(int(&v["spawn"], "x")?, "spawn x")?, position(int(&v["spawn"], "y")?, "spawn y")?),
            goal: (tile(int(&v["goal"], "tx")?, "goal tx")?, tile(int(&v["goal"], "ty")?, "goal ty")?),
            start_tick: ticks(v["start_tick"].as_i64().unwrap_or(0), "start_tick", false)?,
            actions,
            checkpoints,
            section_div,
            section_free,
        })
    }

    pub fn spawn_body(&self) -> Body {
        Body::new(self.spawn.0, self.spawn.1, true)
    }

    /// Whether the body's right edge has passed the goal column.
    pub fn at_goal(&self, b: &Body, p: &PhysicsProfile) -> bool {
        b.x + p.hitbox_w as i64 > self.goal.0 * U
    }

    /// The golden path as button events: right from `start_tick`, jump held for each jump
    /// action's hold. Press times sit exactly on the nearest grid time (`sub_tick_us`).
    pub fn golden_events(&self, song: &Song) -> Vec<[i64; 3]> {
        // The same per-tick jump state as `golden_trace`, emitted on each change.
        let mut ev = vec![[self.start_tick, 0, crate::RIGHT]];
        let mut press_end = i64::MIN;
        for a in self.actions.iter().filter(|a| a.jump) {
            if a.tick < press_end {
                // Still held from the last press: the press only extends the hold.
                ev.retain(|e| !(e[0] == press_end && e[2] == crate::RIGHT));
            } else {
                let t_us = crate::tick_us(a.tick);
                let sub = match self.nearest_grid_us(song, a.section, t_us) {
                    Some(g) if g >= t_us && g - t_us <= crate::SUB_TICK_MAX => g - t_us,
                    _ => 0,
                };
                ev.push([a.tick, sub, crate::RIGHT | crate::JUMP]);
            }
            press_end = a.tick + a.hold;
            ev.push([press_end, 0, crate::RIGHT]);
        }
        ev
    }

    /// The golden body for every tick from `start_tick` until the goal (index = tick − start).
    pub fn golden_trace(&self, p: &PhysicsProfile) -> Vec<Body> {
        let world = GridWorld::new(&self.grid);
        let mut b = self.spawn_body();
        let mut out = vec![b];
        let jumps: Vec<&Action> = self.actions.iter().filter(|a| a.jump).collect();
        let mut next = 0;
        let mut press_end = i64::MIN;
        let mut k = self.start_tick;
        // `from_json` bounds every tick by `MAX_LEVEL_TICK`, so this cannot overflow.
        let stop =
            self.actions.last().map(|a| a.land_tick).unwrap_or(self.start_tick).saturating_add(600 * mpe_core::TICK_HZ);
        while k < stop && !b.dead && !self.at_goal(&b, p) {
            while next < jumps.len() && jumps[next].tick <= k {
                if jumps[next].tick == k {
                    press_end = k + jumps[next].hold;
                }
                next += 1;
            }
            step(&mut b, p, &world, Input::right(k < press_end));
            k += 1;
            out.push(b);
        }
        out
    }

    /// The nearest time of the section's action grid to `t_us`, either side (12 sec 3).
    pub fn nearest_grid_us(&self, song: &Song, section: usize, t_us: i64) -> Option<i64> {
        self.nearest_grid_where(song, section, t_us, t_us, |_| true)
    }

    /// The nearest grid time to `t_us` as heard (13 sec 5). Without a loop, `nearest_grid_us`.
    /// With one, the grid of `[loop_start_us, end_us)` repeats with the audio past `end_us`:
    /// from there on a press is measured against that repeated grid, either side of a seam;
    /// before it, against the song's own grid and the loop's first grid time heard at `end_us`.
    /// Without grid times in the loop, the song's own grid.
    pub fn nearest_heard_grid_us(&self, song: &Song, section: usize, t_us: i64, lp: Option<&LoopMap>) -> Option<i64> {
        let own = self.nearest_grid_us(song, section, t_us);
        let Some(lp) = lp else {
            return own;
        };
        let (lo, hi, len) = (lp.loop_start_us, lp.end_us, lp.len_us());
        // The audio position heard now. Past the end, a loop grid time `g` is heard at
        // `g + (t_us − q)` for `q` one of: `a` (this pass), `a + len` (the tail before the last
        // seam) and `a − len` (the head after the next seam). Before the end, only the head.
        let a = lp.audio_us(t_us);
        let (mut best, qs) = if t_us < hi {
            (own.map(|g| ((g - t_us).abs(), g)), vec![a - len])
        } else {
            (None, vec![a + len, a, a - len])
        };
        for q in qs {
            let Some(g) = self.nearest_grid_where(song, section, q, q.clamp(lo, hi - 1), |g| lo <= g && g < hi) else {
                continue;
            };
            let heard = g + (t_us - q);
            if best.is_none_or(|(d, _)| (heard - t_us).abs() < d) {
                best = Some(((heard - t_us).abs(), heard));
            }
        }
        best.map(|b| b.1).or(own)
    }

    /// The grid time nearest `t_us` among those `keep` accepts, from the beats around `at_us`.
    fn nearest_grid_where(
        &self,
        song: &Song,
        section: usize,
        t_us: i64,
        at_us: i64,
        keep: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        let n = song.n();
        if n == 0 {
            return None;
        }
        let div = self.section_div.get(section).copied().unwrap_or(1).max(1);
        // The beat at or before `at_us` (by sample), then candidates in that beat and its neighbours.
        let s = mpe_core::time::us_to_sample(at_us);
        let b = song.beats.partition_point(|&x| x <= s).saturating_sub(1);
        let mut best: Option<i64> = None;
        for bb in b.saturating_sub(1)..(b + 2).min(n) {
            let parts = if bb + 1 < n { div } else { 1 };
            for k in 0..parts {
                let g = if parts == 1 { song.beats[bb] } else { song.sub_sample(bb, k, parts) };
                let g_us = sample_to_us(g);
                if keep(g_us) && best.is_none_or(|x| (g_us - t_us).abs() < (x - t_us).abs()) {
                    best = Some(g_us);
                }
            }
        }
        best
    }
}
