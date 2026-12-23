//! Replays (12 sec 7): `mpe.replay/1` JSON and a compact binary form of the events.

use crate::loopmap::LoopMap;
use crate::play::{Assists, MAX_PLAY_TICKS};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub level_key: String,
    pub calibration: Value,
    pub engine_version: String,
    pub start_tick: i64,
    /// `[tick, sub_tick_us, buttons]` in play order (ticks go back after a respawn; the first
    /// event of each new attempt carries the `ATTEMPT` bit).
    pub events: Vec<[i64; 3]>,
    /// Ticks played in total (extra field): where the recording stopped.
    pub play_ticks: Option<u64>,
    pub assists: Assists,
    /// The end-of-song loop the audio played (extra field `loop`), so the checker judges
    /// presses during it as they were heard. None: no loop, judged as before.
    pub looped: Option<LoopMap>,
}

/// The longest song time a replay's loop may name: a day.
const MAX_LOOP_US: i64 = 86_400_000_000;
/// Latest tick an event may carry: a level's last tick plus the whole simulation budget. Any
/// tick a run can reach is below it, and its time in µs stays far inside i64 (SPEC-NOTES 57ab).
pub const MAX_EVENT_TICK: i64 = crate::level::MAX_LEVEL_TICK + MAX_PLAY_TICKS as i64;

/// `Err` unless `ev` is `[tick, sub_tick_us, buttons]` with each part in range.
fn check_event(i: usize, ev: &[i64; 3]) -> Result<(), String> {
    if !(0..=MAX_EVENT_TICK).contains(&ev[0])
        || !(0..=crate::SUB_TICK_MAX).contains(&ev[1])
        || !(0..16).contains(&ev[2])
    {
        return Err(format!("replay: events[{i}] out of range"));
    }
    Ok(())
}

pub fn default_calibration() -> Value {
    json!({"schema": "mpe.calibration/1", "audio_offset_us": 0, "visual_offset_us": 0, "input_offset_us": 0, "method": "default"})
}

impl Replay {
    pub fn new(level_key: &str, start_tick: i64, events: Vec<[i64; 3]>) -> Replay {
        Replay {
            level_key: level_key.to_string(),
            calibration: default_calibration(),
            engine_version: crate::selftest::ENGINE_VERSION.to_string(),
            start_tick,
            events,
            play_ticks: None,
            assists: Assists::default(),
            looped: None,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "schema": "mpe.replay/1",
            "level_key": self.level_key,
            "calibration": self.calibration,
            "engine_version": self.engine_version,
            "start_tick": self.start_tick,
            "events": self.events,
        });
        if let Some(n) = self.play_ticks {
            v["play_ticks"] = json!(n);
        }
        let a = &self.assists;
        if a.any() {
            v["assists"] = json!({
                "speed_permille": if a.speed_permille == 0 { 1000 } else { a.speed_permille },
                "beat_cue": a.beat_cue, "auto_jump": a.auto_jump, "wide_windows": a.wide_windows,
            });
        }
        if let Some(lp) = self.looped {
            v["loop"] = json!({"loop_start_us": lp.loop_start_us, "end_us": lp.end_us});
        }
        v
    }

    pub fn from_json(v: &Value) -> Result<Replay, String> {
        if v["schema"].as_str() != Some("mpe.replay/1") {
            return Err("not an mpe.replay/1".into());
        }
        let mut events = Vec::new();
        for (i, e) in v["events"].as_array().ok_or("replay: events")?.iter().enumerate() {
            let get = |k: usize| e.get(k).and_then(|x| x.as_i64()).ok_or_else(|| format!("replay: events[{i}]"));
            let ev = [get(0)?, get(1)?, get(2)?];
            check_event(i, &ev)?;
            events.push(ev);
        }
        let looped = match v.get("loop") {
            None | Some(Value::Null) => None,
            Some(l) => {
                let (s, e) = (l["loop_start_us"].as_i64(), l["end_us"].as_i64());
                match (s, e) {
                    (Some(s), Some(e)) if 0 <= s && s < e && e <= MAX_LOOP_US => {
                        Some(LoopMap::new(s, e).ok_or("replay: loop shorter than 200 ms")?)
                    }
                    _ => return Err("replay: loop".into()),
                }
            }
        };
        // A replay that names its length may not ask for more than the simulation budget: the
        // run would play every tick of it (SPEC-NOTES 57m).
        let play_ticks = match v.get("play_ticks") {
            None | Some(Value::Null) => None,
            Some(n) => match n.as_u64() {
                Some(n) if n <= MAX_PLAY_TICKS => Some(n),
                _ => return Err(format!("replay: play_ticks must be a whole number from 0 to {MAX_PLAY_TICKS}")),
            },
        };
        let a = &v["assists"];
        Ok(Replay {
            level_key: v["level_key"].as_str().ok_or("replay: level_key")?.to_string(),
            calibration: v.get("calibration").cloned().unwrap_or_else(default_calibration),
            engine_version: v["engine_version"].as_str().unwrap_or("").to_string(),
            start_tick: v["start_tick"].as_i64().unwrap_or(0),
            events,
            play_ticks,
            assists: Assists {
                speed_permille: a["speed_permille"].as_i64().unwrap_or(0),
                beat_cue: a["beat_cue"].as_bool().unwrap_or(false),
                auto_jump: a["auto_jump"].as_bool().unwrap_or(false),
                wide_windows: a["wide_windows"].as_bool().unwrap_or(false),
            },
            looped,
        })
    }
}

fn put(out: &mut Vec<u8>, mut v: u64) {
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

fn get(b: &[u8], p: &mut usize) -> Result<u64, String> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*p).ok_or("replay events: truncated")?;
        *p += 1;
        v |= ((x & 0x7f) as u64) << shift;
        if x & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err("replay events: varint too long".into())
}

/// Events as LEB128: count, then per event the zigzag tick delta, `sub_tick_us` and buttons.
pub fn events_to_bytes(ev: &[[i64; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ev.len() * 5 + 4);
    put(&mut out, ev.len() as u64);
    let mut prev = 0i64;
    for e in ev {
        let d = e[0] - prev;
        put(&mut out, ((d << 1) ^ (d >> 63)) as u64);
        put(&mut out, e[1] as u64);
        put(&mut out, e[2] as u64);
        prev = e[0];
    }
    out
}

pub fn events_from_bytes(b: &[u8]) -> Result<Vec<[i64; 3]>, String> {
    let mut p = 0;
    let n = get(b, &mut p)? as usize;
    if n > b.len() {
        return Err("replay events: count larger than the data".into());
    }
    let mut out = Vec::with_capacity(n);
    let mut prev = 0i64;
    for i in 0..n {
        let z = get(b, &mut p)?;
        let d = (z >> 1) as i64 ^ -((z & 1) as i64);
        prev = prev.checked_add(d).ok_or("replay events: tick overflow")?;
        let sub = get(b, &mut p)? as i64;
        let buttons = get(b, &mut p)? as i64;
        let ev = [prev, sub, buttons];
        check_event(i, &ev)?;
        out.push(ev);
    }
    if p != b.len() {
        return Err("replay events: trailing bytes".into());
    }
    Ok(out)
}
