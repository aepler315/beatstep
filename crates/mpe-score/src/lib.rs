//! Rhythm scoring, replays and latency calibration (spec 12). Pure integer functions over a
//! level, its beats and a replay, so the same replay scores the same on every device (SCO-04).

pub mod calib;
pub mod level;
pub mod loopmap;
pub mod play;
pub mod replay;
pub mod score;
pub mod selftest;

pub use calib::{tap_offset, TapResult};
pub use level::Level;
pub use loopmap::LoopMap;
pub use play::{play, Assists, Ctx, Player, Run, RunEvent, Stepped};
pub use replay::Replay;
pub use score::{score, score_with_loop, Grade};

/// Button bits in replay events (12 sec 7).
pub const LEFT: i64 = 1;
pub const RIGHT: i64 = 2;
pub const JUMP: i64 = 4;
/// Marks the first event of an attempt after a respawn (SPEC-NOTES): the simulation only
/// consumes it once it has respawned, so events of different attempts never mix.
pub const ATTEMPT: i64 = 8;
/// Largest `sub_tick_us`: a tick is 4 166.7 µs long.
pub const SUB_TICK_MAX: i64 = 4166;

/// First whole microsecond of song time inside tick `t` (`ceil(t · 10⁶ / 240)`).
pub fn tick_us(t: i64) -> i64 {
    (t * 1_000_000 + mpe_core::TICK_HZ - 1).div_euclid(mpe_core::TICK_HZ)
}

/// `(tick, sub_tick_us)` for a song time in µs (13 sec 3.1).
pub fn tick_sub(us: i64) -> (i64, i64) {
    let t = (us * mpe_core::TICK_HZ).div_euclid(1_000_000);
    (t, us - tick_us(t))
}

/// Plays a replay on a level and returns its `ScoreReport` (the replay checker, 12 sec 7).
/// Presses during the end-of-song loop are judged against the loop the replay carries.
pub fn score_replay(
    level: &serde_json::Value,
    beats: &serde_json::Value,
    p: &mpe_physics::PhysicsProfile,
    r: &Replay,
) -> Result<serde_json::Value, String> {
    let l = Level::from_json(level)?;
    let song = mpe_gen::plan::Song::from_beats(beats);
    let golden = l.golden_trace(p);
    let run = play(&l, p, &song, &r.events, r.play_ticks, r.assists, &golden, false);
    let mut rep = score_with_loop(&l, &song, &run, r.assists, r.looped.as_ref());
    if !r.level_key.is_empty() && r.level_key != l.level_key {
        rep["replay_level_key"] = serde_json::json!(r.level_key);
    }
    Ok(rep)
}
