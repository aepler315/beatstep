//! Browser / Node facade. Every function takes and returns JSON strings so the JS side never
//! touches engine numbers directly.

use mpe_core::selftest;
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// Version string of the core compiled into this module.
#[wasm_bindgen]
pub fn core_version() -> String {
    mpe_core::CORE_VERSION.to_string()
}

/// Determinism lines for `[[name, artifactJson], ...]` (same function the native CLI calls).
#[wasm_bindgen]
pub fn determinism_lines(fixtures_json: &str) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(fixtures_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fixtures = Vec::new();
    for pair in v.as_array().ok_or_else(|| JsValue::from_str("expected an array of [name, artifact]"))? {
        let name = pair[0].as_str().unwrap_or("").to_string();
        fixtures.push((name, pair[1].clone()));
    }
    let mut lines = mpe_physics::selftest::physics_lines();
    lines.extend(mpe_structure::selftest::structure_lines());
    lines.extend(mpe_fingerprint::selftest::fingerprint_lines());
    lines.extend(mpe_gen::selftest::gen_lines(&fixtures));
    lines.extend(mpe_score::selftest::score_lines(&fixtures));
    Ok(selftest::determinism_lines_with(lines, &fixtures).join("\n"))
}

/// Check `vectors/detcore.json` content. Returns a JSON array of failure messages.
#[wasm_bindgen]
pub fn check_detcore_vectors(json: &str) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(serde_json::to_string(&selftest::check_detcore_vectors(&v)).unwrap())
}

/// Content id of a JSON artifact (`sha256:…`).
#[wasm_bindgen]
pub fn content_id(json: &str) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    mpe_core::content_id(&v).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Run `n` physics ticks on the sample level (for the wasm performance check). Returns the final x.
#[wasm_bindgen]
pub fn bench_physics(n: u32) -> f64 {
    use mpe_physics::sim::{step, Body, GridWorld, Input};
    let p = mpe_physics::default_profile();
    let g = mpe_physics::selftest::sample_grid();
    let w = GridWorld::new(&g);
    let mut r = mpe_core::Pcg32::new(1, 2);
    let inputs: Vec<Input> =
        (0..4096).map(|_| Input { left: r.below(8) == 0, right: r.below(4) != 0, jump: r.below(5) == 0 }).collect();
    let mut b = Body::new(mpe_physics::U, 0, true);
    for i in 0..n {
        step(&mut b, &p, &w, inputs[(i & 4095) as usize]);
        if b.dead {
            b = Body::new(mpe_physics::U, 0, true);
        }
    }
    b.x as f64
}

/// Ingest report for a file's bytes (see `mpe_ingest::ingest_report`), as JSON.
#[wasm_bindgen]
pub fn ingest_report(bytes: &[u8], name: &str) -> String {
    mpe_ingest::ingest_report(bytes, Some(name)).to_string()
}

/// Determinism lines for one audio file (same as `mpe-cli determinism-check`), joined by `\n`.
#[wasm_bindgen]
pub fn audio_lines(name: &str, bytes: &[u8]) -> String {
    mpe_structure::selftest::audio_lines(name, bytes).join("\n")
}

/// Determinism lines for one tileset package (same function the native CLI calls).
#[wasm_bindgen]
pub fn tileset_lines(fixtures_json: &str, name: &str, bytes: &[u8]) -> Result<String, JsValue> {
    let v: Value = serde_json::from_str(fixtures_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let fixtures: Vec<(String, Value)> = v
        .as_array()
        .ok_or_else(|| JsValue::from_str("expected an array of [name, artifact]"))?
        .iter()
        .map(|p| (p[0].as_str().unwrap_or("").to_string(), p[1].clone()))
        .collect();
    Ok(mpe_tileset::selftest::tileset_lines(name, bytes, &fixtures).join("\n"))
}

/// The validation report of a `.mptiles` package (`mpe.tileset-report/1`, or the diagnostics
/// alone when it does not load).
#[wasm_bindgen]
pub fn tileset_report(bytes: &[u8]) -> String {
    let r = mpe_tileset::load(bytes);
    let v = match r.value {
        Some(ts) => ts.summary(&r.diags),
        None => serde_json::json!({"diagnostics": r.diags}),
    };
    serde_json::to_string(&v).unwrap()
}

/// The skin of a level (`mpe.skin/1`) with a tileset package. Solid, one-way and hazard roles
/// the package has no art for are drawn with the tiles of `default_bytes`, the default tileset's
/// package (11 sec 8); bytes that do not load fill nothing. Returns `{skin, diagnostics}`.
#[wasm_bindgen]
pub fn skin_level(level_json: &str, bytes: &[u8], default_bytes: &[u8]) -> Result<String, JsValue> {
    let level: Value = serde_json::from_str(level_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let s = mpe_tileset::skin::skin_package(&level, bytes, default_bytes);
    Ok(serde_json::json!({"skin": s.value, "diagnostics": s.diags}).to_string())
}

/// One play of a level for the browser shell (13 sec 2–5). Times cross the boundary as
/// `f64` microseconds (exact up to 2⁵³); the shell owns audio scheduling, input and drawing.
#[wasm_bindgen]
pub struct Game {
    s: mpe_runtime::Session,
    tl: mpe_runtime::Timeline,
    looped: Option<mpe_runtime::LoopMap>,
}

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn parse(json: &str) -> Result<Value, JsValue> {
    serde_json::from_str(json).map_err(js_err)
}

#[wasm_bindgen]
impl Game {
    /// `assists_json`: `{"speed_permille", "beat_cue", "auto_jump", "wide_windows"}`, any
    /// subset; `heard_offset_us`: output latency plus the calibrated audio offset (12 sec 1),
    /// both context time, taken off before the practice speed maps it to song time (SPEC-NOTES 57d).
    #[wasm_bindgen(constructor)]
    pub fn new(
        level_json: &str,
        beats_json: &str,
        physics_json: &str,
        assists_json: &str,
        heard_offset_us: f64,
    ) -> Result<Game, JsValue> {
        let a = parse(assists_json).unwrap_or(Value::Null);
        let assists = mpe_score::Assists {
            speed_permille: a["speed_permille"].as_i64().unwrap_or(1000),
            beat_cue: a["beat_cue"].as_bool().unwrap_or(false),
            auto_jump: a["auto_jump"].as_bool().unwrap_or(false),
            wide_windows: a["wide_windows"].as_bool().unwrap_or(false),
        };
        let s =
            mpe_runtime::Session::from_json(&parse(level_json)?, &parse(beats_json)?, &parse(physics_json)?, assists)
                .map_err(js_err)?;
        let tl = mpe_runtime::Timeline::new(assists.speed_permille, heard_offset_us as i64);
        Ok(Game { s, tl, looped: None })
    }

    /// Grid times per beat that a press in structure section `section` is judged against: 1,
    /// 2 or 4 (12 sec 3, `Level::section_div`). The beat cue flashes on the same grid (12 sec 6).
    pub fn grid_div(&self, section: u32) -> u32 {
        self.s.level().section_div.get(section as usize).map_or(1, |&d| d.clamp(1, 4) as u32)
    }

    /// The section the beat cue should show (12 sec 6): the one a press is judged in now, that
    /// of the platform the player stands on, else `heard`, the section playing (SPEC-NOTES 57ag).
    pub fn cue_section(&self, heard: u32) -> u32 {
        self.s.judging_section().and_then(|s| u32::try_from(s).ok()).unwrap_or(heard)
    }

    /// Song time of the level's first tick, where playback starts.
    pub fn start_song_us(&self) -> f64 {
        mpe_score::tick_us(self.s.level().start_tick) as f64
    }
    pub fn start(&mut self, ctx_us: f64, song_us: f64) {
        self.tl.start(ctx_us as i64, song_us as i64);
    }
    pub fn pause(&mut self, ctx_us: f64) -> f64 {
        self.tl.pause(ctx_us as i64) as f64
    }
    pub fn resume(&mut self, ctx_us: f64) {
        self.tl.resume(ctx_us as i64);
    }
    pub fn playing(&self) -> bool {
        self.tl.playing()
    }
    pub fn song_us(&self, ctx_us: f64) -> f64 {
        self.tl.song_us(ctx_us as i64) as f64
    }
    pub fn heard_us(&self, ctx_us: f64) -> f64 {
        self.tl.heard_us(ctx_us as i64) as f64
    }
    /// Context time at which `song_us` plays; NaN while paused.
    pub fn ctx_at(&self, song_us: f64) -> f64 {
        self.tl.ctx_at(song_us as i64).map(|c| c as f64).unwrap_or(f64::NAN)
    }
    pub fn rate_permille(&self) -> f64 {
        self.tl.rate_permille() as f64
    }
    pub fn set_heard_offset(&mut self, us: f64) {
        self.tl.set_heard_offset(us as i64);
    }

    /// `loop_last_phrase`: past `end_us` the audio repeats from `loop_start_us`. Presses during
    /// the loop are judged against it and the replay carries it (SPEC-NOTES 57b).
    pub fn set_loop(&mut self, loop_start_us: f64, end_us: f64) -> bool {
        self.looped = mpe_runtime::LoopMap::new(loop_start_us as i64, end_us as i64);
        self.s.set_loop(self.looped);
        self.looped.is_some()
    }
    /// Audio position heard at song time `song_us` (the song time itself without a loop).
    pub fn audio_us(&self, song_us: f64) -> f64 {
        self.looped.map(|l| l.audio_us(song_us as i64)).unwrap_or(song_us as i64) as f64
    }
    /// First loop seam at or after `song_us`; NaN without a loop.
    pub fn next_seam(&self, song_us: f64) -> f64 {
        self.looped.map(|l| l.next_seam(song_us as i64) as f64).unwrap_or(f64::NAN)
    }

    /// A button state (`1` left, `2` right, `4` jump) heard at corrected song time `song_us`.
    /// A death found while rolling back to apply it comes back from the next `frame`.
    pub fn input(&mut self, song_us: f64, buttons: u32) -> bool {
        self.s.input(song_us as i64, buttons as i64)
    }

    /// Steps to the tick heard at context time `ctx_us`, at most 60 steps. Returns
    /// `[steps, behind, died, count_in_tick, checkpoint_tick, goal]`. When `behind`, pause the
    /// audio, call `catch_up` and resume; when `died`, fade, then `respawn`.
    pub fn frame(&mut self, ctx_us: f64) -> Vec<f64> {
        let heard = self.tl.heard_us(ctx_us as i64);
        let a = self.s.advance_to(mpe_score::tick_sub(heard.max(0)).0);
        Self::adv(a)
    }
    /// Catches up to the paused song time without a step limit (13 sec 3.2).
    pub fn catch_up(&mut self) -> Vec<f64> {
        let heard = self.tl.heard_us(0);
        let a = self.s.catch_up(mpe_score::tick_sub(heard.max(0)).0);
        Self::adv(a)
    }
    fn adv(a: mpe_runtime::Advance) -> Vec<f64> {
        let (d, ci, cp) = match a.died {
            Some((ci, cp)) => (1.0, ci as f64, cp as f64),
            None => (0.0, f64::NAN, f64::NAN),
        };
        vec![a.steps as f64, a.behind as u8 as f64, d, ci, cp, a.goal as u8 as f64]
    }
    /// After the fade: the count-in plays from context time `ctx_us`.
    pub fn respawn(&mut self, ctx_us: f64) -> f64 {
        let s = mpe_score::tick_us(self.s.tick());
        self.tl.start(ctx_us as i64, s);
        self.s.respawned();
        s as f64
    }

    /// `[x, y, vx, vy, grounded, dead, tick, locked, deaths, done]` (positions in 1/65536 tile).
    pub fn body(&self) -> Vec<f64> {
        body_of(self.s.player(), self.s.done())
    }
    /// What to draw at context time `ctx_us` (12 sec 5, 13 sec 3): the state at song time
    /// `heard + visual_offset_us`, from a kept snapshot when that is behind the simulation and a
    /// discarded prediction when ahead (each up to 250 ms). Same layout as `body`; visual only.
    pub fn visual_body(&self, ctx_us: f64, visual_offset_us: f64) -> Vec<f64> {
        // Only 250 ms either side is reachable; the clamp keeps any typed offset in range.
        let shown = self.tl.heard_us(ctx_us as i64) + (visual_offset_us as i64).clamp(-10_000_000, 10_000_000);
        let p = self.s.visual_state(mpe_score::tick_sub(shown.max(0)).0);
        body_of(&p, self.s.done() && p.tick >= self.s.tick())
    }
    pub fn tick(&self) -> f64 {
        self.s.tick() as f64
    }
    pub fn done(&self) -> bool {
        self.s.done()
    }
    pub fn waiting_for_respawn(&self) -> bool {
        self.s.waiting_for_respawn()
    }
    /// `ScoreReport` (`mpe.score/1`) as canonical JSON.
    pub fn report(&self) -> String {
        mpe_core::jcs::jcs_string(&self.s.report()).unwrap_or_default()
    }
    pub fn replay(&self) -> String {
        mpe_core::jcs::jcs_string(&self.s.replay_json()).unwrap_or_default()
    }
}

fn body_of(p: &mpe_score::Player, done: bool) -> Vec<f64> {
    let b = &p.body;
    vec![
        b.x as f64,
        b.y as f64,
        b.vx as f64,
        b.vy as f64,
        b.grounded as u8 as f64,
        b.dead as u8 as f64,
        p.tick as f64,
        (p.tick < p.locked_until) as u8 as f64,
        p.deaths as f64,
        done as u8 as f64,
    ]
}

/// Scores a replay against a level (`mpe.score/1`, canonical JSON).
#[wasm_bindgen]
pub fn score_replay(
    level_json: &str,
    beats_json: &str,
    physics_json: &str,
    replay_json: &str,
) -> Result<String, JsValue> {
    let p = mpe_physics::PhysicsProfile::from_artifact(&parse(physics_json)?).map_err(js_err)?;
    let r = mpe_score::Replay::from_json(&parse(replay_json)?).map_err(js_err)?;
    let v = mpe_score::score_replay(&parse(level_json)?, &parse(beats_json)?, &p, &r).map_err(js_err)?;
    mpe_core::jcs::jcs_string(&v).map_err(|e| js_err(format!("{e:?}")))
}

/// Tap test (12 sec 5): taps and clicks in µs as JSON arrays. Returns `{"offset_us", "used"}`
/// or `{"try_again": true, "used"}`.
#[wasm_bindgen]
pub fn tap_offset(taps_json: &str, clicks_json: &str) -> Result<String, JsValue> {
    let v = |s: &str| -> Result<Vec<i64>, JsValue> {
        Ok(parse(s)?.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default())
    };
    Ok(match mpe_score::tap_offset(&v(taps_json)?, &v(clicks_json)?) {
        mpe_score::TapResult::Offset { offset_us, used } => format!("{{\"offset_us\":{offset_us},\"used\":{used}}}"),
        mpe_score::TapResult::TryAgain { used } => format!("{{\"try_again\":true,\"used\":{used}}}"),
    })
}

/// Click times (µs) for the tap test, starting at `t0_us`.
#[wasm_bindgen]
pub fn tap_clicks(t0_us: f64) -> Vec<f64> {
    mpe_score::calib::clicks(t0_us as i64).into_iter().map(|c| c as f64).collect()
}

/// A decoded and analysed song (runs in the analysis worker, 13 sec 1). Holds the source PCM
/// for playback (13 sec 2) and the beat artifact.
#[wasm_bindgen]
pub struct Track {
    source: mpe_ingest::SourcePcm,
    beats: Value,
    structure: Value,
    meta: Value,
    diags: Value,
    /// Canonical PCM (05 sec 2.2), kept for the fingerprint and share import.
    pcm: Vec<f32>,
    excerpt: Option<Value>,
}

#[wasm_bindgen]
impl Track {
    /// Decodes `bytes` (WAV, FLAC, MP3, Ogg Vorbis; 05 sec 2), finds the beats (05) and the
    /// structure (06).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8], name: &str) -> Result<Track, JsValue> {
        Track::analyze(mpe_ingest::ingest_bytes(bytes, Some(name)))
    }

    /// The browser fallback (ING-05): `interleaved` is what the browser decoded from
    /// `bytes` at `rate`, used when the built-in decoder cannot read the file. The track carries
    /// `ING_NONCANONICAL_DECODE` and `decode_path: browser_fallback` (SPEC-NOTES 57ad).
    pub fn from_browser_pcm(bytes: &[u8], rate: u32, channels: u32, interleaved: Vec<f32>) -> Result<Track, JsValue> {
        Track::analyze(mpe_ingest::ingest_pcm(bytes, rate, channels as usize, interleaved))
    }

    pub fn rate(&self) -> u32 {
        self.source.rate
    }
    pub fn channels(&self) -> u32 {
        self.source.channels as u32
    }
    pub fn frames(&self) -> f64 {
        self.source.frames() as f64
    }
    /// Frames `[from, from + n)` of channel `ch`, for one playback chunk.
    pub fn channel(&self, ch: u32, from: f64, n: f64) -> Vec<f32> {
        let c = self.source.channels;
        let (from, n) = (from as usize, n as usize);
        let end = (from + n).min(self.source.frames());
        (from.min(end)..end).map(|i| self.source.data[i * c + ch as usize % c.max(1)]).collect()
    }
    pub fn beats_json(&self) -> String {
        self.beats.to_string()
    }
    pub fn structure_json(&self) -> String {
        self.structure.to_string()
    }
    pub fn meta_json(&self) -> String {
        self.meta.to_string()
    }
    pub fn diagnostics_json(&self) -> String {
        self.diags.to_string()
    }
    /// The fingerprint excerpt of this file (07 sec 4).
    pub fn excerpt_json(&mut self) -> String {
        self.excerpt().to_string()
    }
    fn excerpt(&mut self) -> &Value {
        let pcm = &self.pcm;
        self.excerpt.get_or_insert_with(|| {
            let (r, fr) = mpe_fingerprint::records(pcm);
            let onset = mpe_beat::frontend::analyze(pcm).onset;
            mpe_fingerprint::excerpt(&r, fr, &onset, None)
        })
    }
    /// `export_share` (13 sec 6.1): the `.mpshare` bytes of a level generated from this
    /// track with `generate_level(…, tileset, difficulty, salt)`. `tileset_url` (may be empty)
    /// is kept when it is `https://`. Errors carry the diagnostics.
    pub fn share_export(
        &mut self,
        level_json: &str,
        tileset: &[u8],
        tileset_url: &str,
        difficulty: u8,
        salt: u32,
        title: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let level = parse(level_json)?;
        let (spec, rules, info) = match tileset.is_empty() {
            true => {
                let spec = mpe_physics::profile::PhysicsSpec::default_spec();
                let p = mpe_physics::profile::default_profile();
                (spec, mpe_gen::TileRules::default_for(&p.id()), mpe_share::ShareTileset::default())
            }
            false => {
                let ts = mpe_tileset::load(tileset).value.ok_or_else(|| js_err("tileset does not load"))?;
                let info = mpe_share::ShareTileset {
                    tileset_id: Some(ts.id.clone()),
                    package_sha256: Some(ts.package_sha256.clone()),
                    url: (!tileset_url.is_empty()).then(|| tileset_url.to_string()),
                };
                (ts.physics_spec.clone(), ts.rules.clone(), info)
            }
        };
        let params = mpe_gen::GenParams::with(difficulty.clamp(1, 5), salt);
        let (beats, structure) = (self.beats.clone(), self.structure.clone());
        let excerpt = self.excerpt().clone();
        let r = mpe_share::export(&mpe_share::ExportInput {
            title: (!title.is_empty()).then_some(title),
            song_hint: None,
            beats: &beats,
            structure: &structure,
            override_: None,
            excerpt: &excerpt,
            params: &params,
            physics: &spec,
            rules: &rules,
            tileset: info,
            level: &level,
            extras: None,
        });
        let d = serde_json::to_string(&r.diags).unwrap_or_default();
        r.value.ok_or_else(|| JsValue::from_str(&d))
    }
    /// `import_share` (13 sec 6.2) against this file. Returns `{level, report, physics, beats,
    /// structure, map, options, match, title, tileset, diagnostics}`; `level` is null when the
    /// share's level could not be rebuilt. `map` maps the recipient's samples to the
    /// sharer's (`s_share = a·s + c`).
    pub fn share_import(&self, bytes: &[u8]) -> Result<String, JsValue> {
        let r = mpe_share::import(bytes, &self.pcm);
        let d = serde_json::to_value(&r.diags).unwrap_or(Value::Null);
        let Some(i) = r.value else {
            return Err(JsValue::from_str(&serde_json::json!({"diagnostics": d}).to_string()));
        };
        let sh = mpe_share::parse(bytes).value.ok_or_else(|| js_err("share does not parse"))?;
        let v = &sh.json;
        let beats = match v["override"].is_object() {
            true => mpe_beat::overrides::apply(&v["beats"], &v["override"]).value.unwrap_or_else(|| v["beats"].clone()),
            false => v["beats"].clone(),
        };
        let physics =
            mpe_physics::profile::normalize(&sh.physics).value.map(|p| p.to_artifact()).unwrap_or(Value::Null);
        let (level, report) = match i.level {
            Some(o) => (o.level, o.report),
            None => (Value::Null, Value::Null),
        };
        Ok(serde_json::json!({
            "level": level, "report": report, "physics": physics, "beats": beats, "structure": v["structure"],
            "map": i.map.to_json(), "options": i.options, "match": i.matched.map(|m| m.to_json()),
            "title": v["title"], "tileset": v["tileset"], "diagnostics": d,
        })
        .to_string())
    }
}

impl Track {
    fn analyze(ing: mpe_core::Outcome<mpe_ingest::Ingested>) -> Result<Track, JsValue> {
        let mut diags = serde_json::to_value(&ing.diags).unwrap_or(Value::Null);
        let Some(ing) = ing.value else {
            return Err(JsValue::from_str(&serde_json::json!({"diagnostics": diags}).to_string()));
        };
        let r = mpe_beat::analyze_beats(&ing.canonical, &mpe_beat::BeatParams::default());
        if let (Some(a), Value::Array(more)) = (serde_json::to_value(&r.diags).ok(), &mut diags) {
            more.extend(a.as_array().cloned().unwrap_or_default());
        }
        let a = r.value.ok_or_else(|| JsValue::from_str(&serde_json::json!({"diagnostics": diags}).to_string()))?;
        let s = mpe_structure::analyze_structure(&ing.canonical, &a.artifact, &[]);
        if let (Some(d), Value::Array(more)) = (serde_json::to_value(&s.diags).ok(), &mut diags) {
            more.extend(d.as_array().cloned().unwrap_or_default());
        }
        let structure =
            s.value.ok_or_else(|| JsValue::from_str(&serde_json::json!({"diagnostics": diags}).to_string()))?;
        Ok(Track {
            source: ing.source,
            beats: a.artifact,
            structure,
            meta: ing.meta,
            diags,
            pcm: ing.canonical.pcm,
            excerpt: None,
        })
    }
}

/// Generates and verifies a level (10). `tileset` (package bytes, may be empty) supplies the
/// physics and tile rules; without it the defaults are used. Returns `{level, report,
/// physics}` with `level` null when generation failed, and `diagnostics`.
#[wasm_bindgen]
pub fn generate_level(
    beats_json: &str,
    structure_json: &str,
    tileset: &[u8],
    difficulty: u8,
    salt: u32,
) -> Result<String, JsValue> {
    let beats = parse(beats_json)?;
    let st = parse(structure_json)?;
    let (p, rules) = match tileset.is_empty() {
        true => {
            let p = mpe_physics::profile::default_profile();
            let r = mpe_gen::TileRules::default_for(&p.id());
            (p, r)
        }
        false => {
            let ts = mpe_tileset::load(tileset).value.ok_or_else(|| js_err("tileset does not load"))?;
            (ts.physics, ts.rules.clone())
        }
    };
    let (pid, bid, sid) =
        (p.id(), beats["id"].as_str().unwrap_or("").to_string(), st["id"].as_str().unwrap_or("").to_string());
    let params = mpe_gen::GenParams::with(difficulty.clamp(1, 5), salt);
    let r = mpe_gen::generate(&mpe_gen::GenInput {
        beats: &beats,
        beats_id: &bid,
        structure: &st,
        structure_id: &sid,
        override_id: None,
        physics: &p,
        physics_id: &pid,
        rules: &rules,
        params: &params,
        check_softlocks: true,
        transfer: None,
    });
    let (level, report) = match r.value {
        Some(o) => (o.level, o.report),
        None => (Value::Null, Value::Null),
    };
    Ok(serde_json::json!({"level": level, "report": report, "physics": p.to_artifact(), "diagnostics": r.diags})
        .to_string())
}

/// A loaded tileset for the renderer: atlas pixels and where each palette key is drawn.
#[wasm_bindgen]
pub struct TilesetView {
    ts: mpe_tileset::Tileset,
}

#[wasm_bindgen]
impl TilesetView {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<TilesetView, JsValue> {
        let r = mpe_tileset::load(bytes);
        let diags = serde_json::to_string(&r.diags).unwrap_or_default();
        r.value.map(|ts| TilesetView { ts }).ok_or_else(|| JsValue::from_str(&diags))
    }
    /// Fills solid, one-way and hazard roles this tileset has no art for with the tiles of the
    /// package `default_bytes` (the default tileset), so every collision cell of a level made
    /// with other tile rules is drawn. Returns the role names filled, as JSON.
    pub fn fill_missing_roles(&mut self, default_bytes: &[u8]) -> String {
        let filled = match mpe_tileset::load(default_bytes).value {
            Some(base) => self.ts.fill_missing_roles(&base),
            None => Vec::new(),
        };
        serde_json::to_string(&filled.iter().map(|r| r.name()).collect::<Vec<_>>()).unwrap_or_default()
    }
    /// `{tile_px, atlases: [[w, h]], tiles: {key: {role, atlas, frames, anim, fps}}, parallax}`.
    pub fn info(&self) -> String {
        let ts = &self.ts;
        let tiles: serde_json::Map<String, Value> = ts
            .tiles
            .iter()
            .map(|t| {
                (
                    t.key.clone(),
                    serde_json::json!({"role": t.role.name(), "atlas": t.atlas, "frames": t.frames,
                        "anim": format!("{:?}", t.anim).to_lowercase(), "fps": t.fps}),
                )
            })
            .collect();
        let atlases: Vec<Value> = ts
            .atlases
            .iter()
            .map(|a| a.as_ref().map(|i| serde_json::json!([i.width, i.height])).unwrap_or(Value::Null))
            .collect();
        let parallax: Vec<Value> = ts
            .parallax
            .iter()
            .map(|p| {
                let dims = ts.parallax_images.get(&p.file).map(|i| [i.width, i.height]);
                serde_json::json!({"file": p.file, "factor_permille": p.factor_permille, "beat_pulse": p.beat_pulse, "size": dims})
            })
            .collect();
        serde_json::json!({"name": ts.name, "tile_px": ts.tile_px, "atlases": atlases, "tiles": tiles, "parallax": parallax,
            "sfx": ts.sfx.keys().collect::<Vec<_>>()})
        .to_string()
    }
    /// RGBA pixels of atlas `i` (empty when it did not load).
    pub fn atlas_rgba(&self, i: usize) -> Vec<u8> {
        self.ts.atlases.get(i).and_then(|a| a.as_ref()).map(|a| a.rgba.clone()).unwrap_or_default()
    }
    pub fn parallax_rgba(&self, file: &str) -> Vec<u8> {
        self.ts.parallax_images.get(file).map(|a| a.rgba.clone()).unwrap_or_default()
    }
    /// The encoded bytes of a sound effect (`goal`, `jump`, …).
    pub fn sfx(&self, key: &str) -> Vec<u8> {
        self.ts.sfx.get(key).cloned().unwrap_or_default()
    }
    /// The skin (`mpe.skin/1`) of a level, with its diagnostics.
    pub fn skin(&self, level_json: &str) -> Result<String, JsValue> {
        let s = mpe_tileset::skin(&parse(level_json)?, &self.ts);
        Ok(serde_json::json!({"skin": s.value, "diagnostics": s.diags}).to_string())
    }
}

/// Checks a downloaded package before it is cached (11 sec 8, TS-10): with an expected hash
/// from an index, a mismatch is a warning and the package is not used. Returns
/// `{ok, package_sha256, diagnostics}`.
#[wasm_bindgen]
pub fn tileset_check(bytes: &[u8], expected_sha256: &str) -> String {
    let r = if expected_sha256.is_empty() {
        mpe_tileset::load(bytes)
    } else {
        mpe_tileset::load_expecting(bytes, expected_sha256)
    };
    let sha = r.value.as_ref().map(|t| t.package_sha256.clone());
    serde_json::json!({"ok": sha.is_some(), "package_sha256": sha, "diagnostics": r.diags}).to_string()
}

/// The largest package the client downloads (the zip reader's own cap).
#[wasm_bindgen]
pub fn tileset_max_bytes() -> f64 {
    mpe_tileset::zip::MAX_PACKAGE as f64
}

/// Neural-tier timing (BEAT-13 estimates): runs the network on `frames` frames of a silent
/// spectrogram with random weights shaped like the small Beat This model (8 MB). Returns the
/// number of beat logits; the caller times the call.
#[wasm_bindgen]
pub fn nn_bench(frames: u32) -> u32 {
    use mpe_beat::nn;
    let shape = nn::weights::Shape { stem_dim: 32, head_dim: 32, transformer_dim: 128, n_layers: 6 };
    let bytes = nn::weights::random("bench", shape, 1);
    let Ok(m) = nn::Weights::parse(&bytes).and_then(|w| nn::BeatThis::from_weights(&w)) else {
        return 0;
    };
    let n = frames as usize;
    let (beat, _) = nn::model::predict(&m, &vec![0.0f32; n * nn::mel::N_MELS], n);
    beat.len() as u32
}
