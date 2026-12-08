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
    /// Output latency plus the player's audio offset, subtracted to get the time heard.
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

    /// Song time the player hears at context time `ctx_us` (12 sec 1).
    pub fn heard_us(&self, ctx_us: i64) -> i64 {
        self.song_us(ctx_us) - self.heard_offset_us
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

/// `loop_last_phrase` (10 sec 4.3, 13 sec 5): past `end_us` the audio repeats
/// `[loop_start_us, end_us)` with a 50 ms crossfade at each seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopMap {
    pub loop_start_us: i64,
    pub end_us: i64,
}

pub const CROSSFADE_US: i64 = 50_000;

impl LoopMap {
    pub fn new(loop_start_us: i64, end_us: i64) -> Option<LoopMap> {
        // A loop shorter than a few crossfades would only stutter.
        (end_us - loop_start_us >= 4 * CROSSFADE_US).then_some(LoopMap { loop_start_us, end_us })
    }

    pub fn len_us(&self) -> i64 {
        self.end_us - self.loop_start_us
    }

    /// Audio position heard at song time `song_us`.
    pub fn audio_us(&self, song_us: i64) -> i64 {
        if song_us < self.end_us {
            song_us
        } else {
            self.loop_start_us + (song_us - self.loop_start_us).rem_euclid(self.len_us())
        }
    }

    /// The `k`th seam (k ≥ 0): the song time where the audio jumps back to `loop_start_us`.
    pub fn seam_us(&self, k: i64) -> i64 {
        self.end_us + k * self.len_us()
    }

    /// The first seam at or after `song_us`.
    pub fn next_seam(&self, song_us: i64) -> i64 {
        if song_us <= self.end_us {
            self.end_us
        } else {
            let k = (song_us - self.end_us + self.len_us() - 1) / self.len_us();
            self.seam_us(k)
        }
    }

    /// Crossfade gains in permille at song time `song_us`: (outgoing tail, incoming head). The
    /// outgoing source keeps playing past the seam for 50 ms of the audio after `end_us`
    /// (silence when the song ends there); the incoming head starts at `loop_start_us`. Both are
    /// linear, so they sum to 1000 across the fade.
    pub fn fade(&self, song_us: i64) -> (i64, i64) {
        if song_us < self.end_us {
            return (1000, 0);
        }
        let into = (song_us - self.loop_start_us).rem_euclid(self.len_us());
        if into < CROSSFADE_US {
            let incoming = into * 1000 / CROSSFADE_US;
            (1000 - incoming, incoming)
        } else {
            (0, 1000)
        }
    }

    /// Picks the loop from the phrase starts (in song µs) and the audio end: the last phrase
    /// start that leaves a loop of at least 4 s, else the last 8 s.
    pub fn last_phrase(phrase_starts_us: &[i64], end_us: i64) -> Option<LoopMap> {
        let start = phrase_starts_us
            .iter()
            .rev()
            .copied()
            .find(|&s| s < end_us && end_us - s >= 4_000_000)
            .unwrap_or((end_us - 8_000_000).max(0));
        LoopMap::new(start, end_us)
    }
}
