//! The end-of-song loop (13 sec 5) in integer microseconds: past the audio's end, song time
//! keeps rising while the last phrase repeats. The runtime schedules audio with it and the
//! scorer judges presses during the loop against the beats as they are heard (SPEC-NOTES 57b).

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
