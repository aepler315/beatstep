//! The game runtime (spec 13) in plain integer Rust, so the browser shell stays thin and the
//! same code is tested natively: the song clock (sec 2), fixed 240 Hz stepping against song
//! time (sec 3), input rollback (sec 3.1), resync (sec 3.2), respawn hand-off (sec 4) and the
//! end-of-song loop (sec 5), and the visual-only state drawn at the visual offset (sec 3,
//! 12 sec 5). JS only schedules audio, reads timestamps and draws.

pub mod clock;

pub use clock::{LoopMap, Timeline};

use mpe_gen::plan::Song;
use mpe_physics::PhysicsProfile;
use mpe_score::{tick_sub, Assists, Ctx, Level, Player, Replay, RunEvent, Stepped, ATTEMPT};
use serde_json::Value;
use std::collections::VecDeque;

/// Snapshots kept for rollback: 60 ticks, 250 ms.
pub const ROLLBACK_TICKS: usize = 60;
/// Steps per frame before the runtime asks for a resync.
pub const MAX_STEPS: u32 = 60;
/// Ticks the visual state reaches ahead of the simulation by prediction: 250 ms, as far as the
/// snapshots reach behind it.
pub const VISUAL_AHEAD_TICKS: i64 = ROLLBACK_TICKS as i64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Advance {
    pub steps: u32,
    /// Still behind the target after `MAX_STEPS`: pause audio, catch up, resume (sec 3.2).
    pub behind: bool,
    /// Died: `(count_in_tick, checkpoint_tick)`. The session waits for `respawned()`, after
    /// the fade, once audio has been scheduled from the count-in.
    pub died: Option<(i64, i64)>,
    pub goal: bool,
}

/// One play of a level.
pub struct Session {
    cx: Ctx,
    pl: Player,
    out: Vec<RunEvent>,
    /// State before each of the last ticks, with the trace length at that point.
    snaps: VecDeque<(Player, usize)>,
    /// Events applied in this attempt, in order (ticks rise within an attempt).
    attempt: Vec<[i64; 3]>,
    /// Every event, in play order, for the replay.
    recorded: Vec<[i64; 3]>,
    /// Events that arrived for a tick the simulation has not reached.
    pending: Vec<[i64; 3]>,
    waiting: bool,
    /// A death not yet returned by `advance_to` / `catch_up`: one found while re-simulating
    /// after a late input (sec 3.1) is reported by the next advance, so the shell still fades
    /// and respawns (sec 4).
    unreported_death: Option<(i64, i64)>,
    done: bool,
    /// The end-of-song loop the audio plays, for judging and the replay.
    looped: Option<LoopMap>,
    pub late_events: u32,
    pub rollbacks: u64,
    pub resimulated_ticks: u64,
    pub trace: Option<Vec<[i64; 7]>>,
}

impl Session {
    pub fn new(level: Level, p: PhysicsProfile, song: Song, assists: Assists) -> Session {
        let golden = level.golden_trace(&p);
        let cx = Ctx::new(level, p, song, golden, assists);
        let pl = Player::new(&cx);
        Session {
            cx,
            pl,
            out: Vec::new(),
            snaps: VecDeque::new(),
            attempt: Vec::new(),
            recorded: Vec::new(),
            pending: Vec::new(),
            waiting: false,
            unreported_death: None,
            done: false,
            looped: None,
            late_events: 0,
            rollbacks: 0,
            resimulated_ticks: 0,
            trace: None,
        }
    }

    pub fn from_json(level: &Value, beats: &Value, physics: &Value, assists: Assists) -> Result<Session, String> {
        let l = Level::from_json(level)?;
        let p = PhysicsProfile::from_artifact(physics).map_err(|e| format!("physics: {e:?}"))?;
        Ok(Session::new(l, p, Song::from_beats(beats), assists))
    }

    pub fn with_trace(mut self) -> Session {
        self.trace = Some(Vec::new());
        self
    }

    pub fn level(&self) -> &Level {
        &self.cx.level
    }
    pub fn player(&self) -> &Player {
        &self.pl
    }
    /// The structure section whose grid the next press is judged on: that of the action whose
    /// platform the player stands on, or `None` off every action's platform (12 sec 3 and 6,
    /// SPEC-NOTES 57ag).
    pub fn judging_section(&self) -> Option<usize> {
        self.pl.standing_on().and_then(|a| self.cx.level.actions.get(a)).map(|a| a.section)
    }
    pub fn tick(&self) -> i64 {
        self.pl.tick
    }
    pub fn done(&self) -> bool {
        self.done
    }
    pub fn waiting_for_respawn(&self) -> bool {
        self.waiting
    }
    /// Locked during a count-in.
    pub fn locked(&self) -> bool {
        self.pl.tick < self.pl.locked_until
    }

    /// The end-of-song loop the audio plays (13 sec 5): presses during it are judged against
    /// the beats as heard, and the replay carries it for the checker.
    pub fn set_loop(&mut self, lp: Option<LoopMap>) {
        self.looped = lp;
    }

    /// The state to draw for tick `tick` (13 sec 3, 12 sec 5), visual only: nothing here
    /// changes the simulation, judging or the replay. Behind the simulation it is the kept
    /// snapshot of that tick, or the oldest kept one when the tick is older (after a respawn,
    /// the current state until snapshots are kept again). Ahead of it, a copy is stepped with
    /// the buttons held now and any events already queued for those ticks, at most
    /// `VISUAL_AHEAD_TICKS`, stopping before a death or at the goal; the copy is dropped. While
    /// waiting for a respawn, or after the goal, nothing is predicted.
    pub fn visual_state(&self, tick: i64) -> Player {
        if tick < self.pl.tick {
            return self
                .snaps
                .iter()
                .find(|s| s.0.tick >= tick)
                .map(|s| s.0.clone())
                .unwrap_or_else(|| self.pl.clone());
        }
        let mut pl = self.pl.clone();
        if self.done || self.waiting {
            return pl;
        }
        let stop = tick.min(self.pl.tick + VISUAL_AHEAD_TICKS);
        let mut queued = self.pending.clone();
        queued.sort_by_key(|e| e[0]);
        let mut next = 0;
        let mut scratch = Vec::new();
        while pl.tick < stop {
            while next < queued.len() && queued[next][0] <= pl.tick {
                pl.apply(queued[next]);
                next += 1;
            }
            let before = pl.clone();
            match pl.step(&self.cx, &mut scratch, None) {
                Stepped::Died => return before,
                Stepped::Goal => break,
                _ => {}
            }
        }
        pl
    }

    fn step_once(&mut self) -> Stepped {
        let tl = self.trace.as_ref().map(|t| t.len()).unwrap_or(0);
        self.snaps.push_back((self.pl.clone(), tl));
        if self.snaps.len() > ROLLBACK_TICKS {
            self.snaps.pop_front();
        }
        let t = self.pl.tick;
        // Events due by this tick, in tick order and then arrival order.
        self.pending.sort_by_key(|e| e[0]);
        let due = self.pending.partition_point(|e| e[0] <= t);
        for mut e in self.pending.drain(..due).collect::<Vec<_>>() {
            if e[0] < t {
                // Only reachable for an event clamped elsewhere; it acts now.
                e = [t, 0, e[2]];
            }
            self.apply(e);
        }
        let r = self.pl.step(&self.cx, &mut self.out, self.trace.as_mut());
        match r {
            Stepped::Died => {
                self.waiting = true;
                self.unreported_death = Some(self.pl.respawn_ticks());
                self.snaps.clear();
                self.attempt.clear();
                // Events still queued come after the death and no longer act, but the newest one
                // is what the player holds now (a key let go during the fade stays let go,
                // 13 sec 4.4). They are in tick order, then arrival order.
                let held = self.pending.last().map_or(self.pl.buttons, |e| e[2]);
                self.pending.clear();
                // The next attempt starts with the buttons held now, marked for the replay.
                let e = [self.pl.tick, 0, held | ATTEMPT];
                self.recorded.push(e);
                self.pl.apply(e);
                self.attempt.push(e);
            }
            Stepped::Goal => self.done = true,
            _ => {}
        }
        r
    }

    fn apply(&mut self, e: [i64; 3]) {
        self.pl.apply(e);
        self.recorded.push(e);
        self.attempt.push(e);
    }

    /// Steps toward `target_tick`, at most `MAX_STEPS` steps.
    pub fn advance_to(&mut self, target_tick: i64) -> Advance {
        self.advance(target_tick, MAX_STEPS)
    }

    /// Steps toward `target_tick` without a step limit (catching up during a resync).
    pub fn catch_up(&mut self, target_tick: i64) -> Advance {
        self.advance(target_tick, u32::MAX)
    }

    fn advance(&mut self, target: i64, max: u32) -> Advance {
        let mut a = Advance::default();
        while !self.done && !self.waiting && self.pl.tick < target && a.steps < max {
            a.steps += 1;
            if self.step_once() == Stepped::Goal {
                a.goal = true;
            }
        }
        // A death in these steps, or in a rollback since the last advance.
        a.died = self.unreported_death.take();
        a.behind = !self.done && !self.waiting && self.pl.tick < target;
        a
    }

    /// Audio has been scheduled from the count-in: the session follows the clock again.
    pub fn respawned(&mut self) {
        self.waiting = false;
        self.unreported_death = None;
    }

    /// A button change at song time `song_us` (already corrected, 12 sec 1). Returns true when
    /// it was applied by rolling back. A death found while re-simulating is returned by the
    /// next `advance_to` or `catch_up`.
    pub fn input(&mut self, song_us: i64, buttons: i64) -> bool {
        let (tick, sub) = tick_sub(song_us.max(0));
        self.input_at([tick, sub, buttons & 7])
    }

    pub fn input_at(&mut self, e: [i64; 3]) -> bool {
        if self.done {
            return false;
        }
        if self.waiting {
            // During the fade the old song time no longer counts: the buttons take effect at
            // the start of the count-in.
            self.pending.push([self.pl.tick, 0, e[2]]);
            return false;
        }
        if e[0] >= self.pl.tick {
            self.pending.push(e);
            return false;
        }
        // Late: roll back to the event's tick, or to the oldest kept tick.
        let Some(oldest) = self.snaps.front().map(|s| s.0.tick) else {
            let mut e = e;
            e[0] = self.pl.tick;
            self.late_events += 1;
            self.pending.push(e);
            return false;
        };
        let mut e = e;
        if e[0] < oldest {
            e[0] = oldest;
            e[1] = 0;
            self.late_events += 1;
        }
        let now = self.pl.tick;
        let k = self.snaps.iter().position(|s| s.0.tick == e[0]).unwrap_or(0);
        let (snap, tl) = self.snaps[k].clone();
        self.snaps.truncate(k);
        self.pl = snap;
        self.out.truncate(self.pl.events_len);
        if let Some(t) = self.trace.as_mut() {
            t.truncate(tl);
        }
        // Undo the events applied from that tick on, then replay them with the new one in place.
        let keep = self.attempt.iter().position(|x| x[0] >= e[0]).unwrap_or(self.attempt.len());
        let mut redo: Vec<[i64; 3]> = self.attempt.split_off(keep);
        let undone = redo.len();
        self.recorded.truncate(self.recorded.len() - undone);
        let at = redo.iter().position(|x| x[0] > e[0]).unwrap_or(redo.len());
        redo.insert(at, e);
        redo.append(&mut self.pending);
        self.pending = redo;
        self.rollbacks += 1;
        // Count the steps taken: a death in the re-run moves the tick back to the checkpoint,
        // so the tick difference can be negative.
        let mut steps: u64 = 0;
        while !self.done && !self.waiting && self.pl.tick < now {
            self.step_once();
            steps += 1;
        }
        self.resimulated_ticks = self.resimulated_ticks.saturating_add(steps);
        true
    }

    /// The replay of everything played so far (12 sec 7).
    pub fn replay(&self) -> Replay {
        let l = &self.cx.level;
        let mut r = Replay::new(&l.level_key, l.start_tick, self.recorded.clone());
        r.play_ticks = Some(self.pl.play_ticks);
        r.assists = self.cx.assists;
        r.looped = self.looped;
        r
    }

    /// The replay as JSON, with the count of events that arrived over 250 ms late
    /// (13 sec 3.1; applied at the oldest kept tick).
    pub fn replay_json(&self) -> Value {
        let mut v = self.replay().to_json();
        if self.late_events > 0 {
            v["late_events"] = self.late_events.into();
        }
        v
    }

    /// The `ScoreReport` so far (final once `done`).
    pub fn report(&self) -> Value {
        let run = mpe_score::Run {
            events: self.out.clone(),
            deaths: self.pl.deaths,
            cleared: self.pl.cleared,
            tick: self.pl.tick,
            play_ticks: self.pl.play_ticks,
            trace: Vec::new(),
        };
        let mut v =
            mpe_score::score_with_loop(&self.cx.level, &self.cx.song, &run, self.cx.assists, self.looped.as_ref());
        if self.late_events > 0 {
            v["late_events"] = self.late_events.into();
        }
        v
    }
}
