//! The song clock (13 sec 2, 12 sec 1) and the end-of-song loop (13 sec 5), in integer
//! microseconds. "Song time" is game time: it keeps rising past the end of the audio while
//! the last phrase loops, and `LoopMap` says which audio position is heard at a song time.

/// Maps the audio context's clock to song time. Every value is in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
    /// While playing: the context time and song time of the last start or resume.
    anchor: Option<(i64, i64)>,
    /// Song time while paused, and the start point before the first start.
    paused_at: i64,
    /// Playback rate in permille (the speed assist, 12 sec 6).
    rate_permille: i64,
    /// Output latency plus the player's audio offset, subtracted to get the time heard. Both
    /// are context (real) time, so at a practice speed this is `rate` times as much song time
    /// (SPEC-NOTES 57d).
    heard_offset_us: i64,
}

fn floor_div(a: i128, b: i128) -> i64 {
    a.div_euclid(b) as i64
}

impl Timeline {
    pub fn new(rate_permille: i64, heard_offset_us: i64) -> Timeline {
        Timeline { anchor: None, paused_at: 0, rate_permille: rate_permille.clamp(250, 4000), heard_offset_us }
    }

    pub fn playing(&self) -> bool {
        self.anchor.is_some()
    }

    pub fn rate_permille(&self) -> i64 {
        self.rate_permille
    }

    /// Song time at context time `ctx_us`, as sent to the speakers.
    pub fn song_us(&self, ctx_us: i64) -> i64 {
        match self.anchor {
            None => self.paused_at,
            Some((c0, s0)) => s0 + floor_div((ctx_us - c0) as i128 * self.rate_permille as i128, 1000),
        }
    }

    /// Song time the player hears at context time `ctx_us` (12 sec 1): what was sent to the
    /// speakers `heard_offset_us` of context time earlier. While paused, the paused song time
    /// less that offset through the rate, where the clock left off.
    pub fn heard_us(&self, ctx_us: i64) -> i64 {
        match self.anchor {
            None => self.paused_at - floor_div(self.heard_offset_us as i128 * self.rate_permille as i128, 1000),
            Some(_) => self.song_us(ctx_us - self.heard_offset_us),
        }
    }

    /// The context time at which song time `song_us` plays (for scheduling audio).
    pub fn ctx_at(&self, song_us: i64) -> Option<i64> {
        self.anchor.map(|(c0, s0)| c0 + floor_div((song_us - s0) as i128 * 1000, self.rate_permille as i128))
    }

    /// Starts or resumes at context time `ctx_us` from the paused song time.
    pub fn resume(&mut self, ctx_us: i64) {
        if self.anchor.is_none() {
            self.anchor = Some((ctx_us, self.paused_at));
        }
    }

    /// Starts at context time `ctx_us` from song time `song_us`.
    pub fn start(&mut self, ctx_us: i64, song_us: i64) {
        self.anchor = Some((ctx_us, song_us));
    }

    /// Pauses at context time `ctx_us`; returns the song time it stopped at.
    pub fn pause(&mut self, ctx_us: i64) -> i64 {
        if self.anchor.is_some() {
            self.paused_at = self.song_us(ctx_us);
            self.anchor = None;
        }
        self.paused_at
    }

    /// Moves to `song_us`, paused.
    pub fn seek(&mut self, song_us: i64) {
        self.anchor = None;
        self.paused_at = song_us;
    }

    /// Changes the rate without a jump in song time.
    pub fn set_rate(&mut self, ctx_us: i64, rate_permille: i64) {
        let s = self.song_us(ctx_us);
        self.rate_permille = rate_permille.clamp(250, 4000);
        if self.anchor.is_some() {
            self.anchor = Some((ctx_us, s));
        }
    }

    pub fn set_heard_offset(&mut self, heard_offset_us: i64) {
        self.heard_offset_us = heard_offset_us;
    }
}

// The end-of-song loop lives in mpe-score, which judges presses against it (SPEC-NOTES 57b).
pub use mpe_score::loopmap::{LoopMap, CROSSFADE_US};
