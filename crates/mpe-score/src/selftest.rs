//! Determinism lines for scoring (SCO-04): the golden replay and a scripted imperfect replay
//! of the difficulty-3 fixture level, scored as canonical JSON.

use crate::{score_replay, Replay, JUMP, RIGHT};
use mpe_core::content_id;
use mpe_physics::PhysicsProfile;
use serde_json::Value;

pub const ENGINE_VERSION: &str = "mpe-score/1.0.0";

/// A replay that shifts each golden jump (press and release together) by a cycling offset of
/// −90, −50, −20, 0, 20, 50, 90 or 140 ms.
pub fn scripted_events(golden: &[[i64; 3]]) -> Vec<[i64; 3]> {
    const SHIFT: [i64; 8] = [-90_000, -50_000, -20_000, 0, 20_000, 50_000, 90_000, 140_000];
    let mut out = Vec::new();
    let mut n = 0usize;
    let mut shift = 0i64;
    for (i, e) in golden.iter().enumerate() {
        let pressed = e[2] & JUMP != 0;
        if pressed {
            shift = SHIFT[n % 8];
            n += 1;
        }
        let s = if pressed || (i > 0 && golden[i - 1][2] & JUMP != 0) { shift } else { 0 };
        let (t, sub) = crate::tick_sub(crate::tick_us(e[0]) + e[1] + s);
        out.push([t.max(0), sub, e[2] | (RIGHT & e[2])]);
    }
    out.sort_by_key(|e| e[0]);
    out
}

pub fn score_lines(fixtures: &[(String, Value)]) -> Vec<(String, String)> {
    let get = |n: &str| fixtures.iter().find(|f| f.0 == n).map(|f| &f.1);
    let (Some(beats), Some(phys)) = (get("beats_click_120"), get("physics_default")) else {
        return Vec::new();
    };
    let Ok(p) = PhysicsProfile::from_artifact(phys) else {
        return vec![("score.error".into(), "physics fixture does not load".into())];
    };
    let mut out = Vec::new();
    for (d, lv) in mpe_gen::selftest::fixture_levels(fixtures, 3..=3) {
        let Some((level, _)) = lv else {
            out.push((format!("score.d{d}"), "ERROR:no level".into()));
            continue;
        };
        let Ok(l) = crate::Level::from_json(&level) else {
            out.push((format!("score.d{d}"), "ERROR:level".into()));
            continue;
        };
        let song = mpe_gen::plan::Song::from_beats(beats);
        let golden = l.golden_events(&song);
        let h = |r: Result<Value, String>| match r {
            Ok(v) => content_id(&v).unwrap_or_else(|e| format!("ERROR:{e}")),
            Err(e) => format!("ERROR:{e}"),
        };
        let g = Replay::new(&l.level_key, l.start_tick, golden.clone());
        out.push((format!("score.d{d}.golden"), h(score_replay(&level, beats, &p, &g))));
        let s = Replay::new(&l.level_key, l.start_tick, scripted_events(&golden));
        out.push((format!("score.d{d}.scripted"), h(score_replay(&level, beats, &p, &s))));
    }
    out
}
