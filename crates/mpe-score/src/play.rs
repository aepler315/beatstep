//! Plays a replay through the physics (13 sec 3–5): button events, deaths, respawns with a
//! one-bar count-in, the goal. Emits what judging needs: takeoffs attributed by place
//! (12 sec 2), platforms left without a jump, respawns.

use crate::level::Level;
use crate::{tick_us, ATTEMPT, JUMP, LEFT, RIGHT};
use mpe_core::grid::{ONE_WAY, SOLID};
use mpe_core::time::sample_to_tick;
use mpe_gen::plan::Song;
use mpe_physics::sim::col;
use mpe_physics::{step, Body, GridWorld, Input, PhysicsProfile, U};

/// Assist options (12 sec 6). None changes the level; any one sets `assist` in the report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Assists {
    /// Practice speed in permille (1000 = normal). Changes only playback; ticks follow song time.
    pub speed_permille: i64,
    pub beat_cue: bool,
    pub auto_jump: bool,
    pub wide_windows: bool,
}

impl Assists {
    pub fn any(&self) -> bool {
        (self.speed_permille != 0 && self.speed_permille != 1000)
            || self.beat_cue
            || self.auto_jump
            || self.wide_windows
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvent {
    /// A jump left the platform owned by `action`; `press_us` is the song time of the press
    /// that caused it (the jump buffer may carry an earlier press into the takeoff).
    Takeoff { action: usize, press_tick: i64, press_us: i64 },
    /// The player left the platform owned by `action` without a jump (fell, walked off, died).
    Left { action: usize },
    /// Death at `tick`, respawn at the checkpoint whose tick is `checkpoint_tick` (spawn: start).
    Respawn { tick: i64, checkpoint_tick: i64 },
}

#[derive(Debug, Clone)]
pub struct Run {
    pub events: Vec<RunEvent>,
    pub deaths: u32,
    pub cleared: bool,
    /// Song tick at the end of the run.
    pub tick: i64,
    /// Ticks played in total, every attempt and count-in included.
    pub play_ticks: u64,
    /// `[tick, x, y, vx, vy, grounded, dead]` per played tick (only when asked for).
    pub trace: Vec<[i64; 7]>,
}

/// Where each jump action's platform is, from the golden path: action `i` owns ground row
/// `row` from column `from` to `to` (feet stand at `row`, on cells of row `row − 1`).
struct Owners {
    rows: Vec<(i64, i64, i64, usize)>,
}

fn ground(level: &Level, c: i64, row: i64) -> bool {
    let t = level.grid.get(c, row - 1);
    t == SOLID || t == ONE_WAY
}

/// The ground column under a standing body nearest its centre.
fn feet_col(level: &Level, b: &Body, p: &PhysicsProfile) -> Option<(i64, i64)> {
    let row = b.y.div_euclid(U);
    let (c0, c1) = (col(b.x), col(b.x + p.hitbox_w as i64 - 1));
    let mid = col(b.x + p.hitbox_w as i64 / 2);
    (c0..=c1).filter(|&c| ground(level, c, row)).min_by_key(|&c| ((c - mid).abs(), c)).map(|c| (row, c))
}

/// The tick whose golden body stands where a jump pressed at `press` takes off: `press` when
/// the body is grounded then, else the first grounded tick within the jump buffer after it (a
/// press buffered before landing), else the last grounded tick within coyote time before it.
fn takeoff_tick<'a>(at: &impl Fn(i64) -> Option<&'a Body>, press: i64, p: &PhysicsProfile) -> i64 {
    let grounded = |t: i64| at(t).is_some_and(|b| b.grounded);
    if grounded(press) {
        return press;
    }
    let ahead = (press + 1..=press + i64::from(p.jump_buffer_ticks) + 1).find(|&t| grounded(t));
    let behind = || (press - i64::from(p.coyote_ticks) - 1..press).rev().find(|&t| grounded(t));
    ahead.or_else(behind).unwrap_or(press)
}

impl Owners {
    fn new(level: &Level, golden: &[Body], p: &PhysicsProfile) -> Owners {
        let at = |t: i64| golden.get((t - level.start_tick).max(0) as usize).or(golden.last());
        let mut rows: Vec<(i64, i64, i64, usize)> = Vec::new();
        let mut prev_tick = level.start_tick - 1;
        let width = level.grid.width as i64;
        for (i, a) in level.actions.iter().enumerate() {
            if !a.jump {
                prev_tick = a.tick;
                continue;
            }
            // The platform the golden jump leaves from: where the body stands at the press, or,
            // for a press made in the air, where it stands when the jump actually takes off: on
            // landing for a buffered press, before leaving the edge for one in coyote time
            // (SPEC-NOTES 57ai).
            let take = takeoff_tick(&at, a.tick, p);
            let Some(b) = at(take) else { continue };
            let Some((row, c)) = feet_col(level, b, p) else {
                prev_tick = a.tick.max(take);
                continue;
            };
            let (mut lo, mut hi) = (c, c);
            while lo > 0 && ground(level, lo - 1, row) {
                lo -= 1;
            }
            while hi + 1 < width && ground(level, hi + 1, row) {
                hi += 1;
            }
            // Where the golden path first stands on this row since the previous action.
            let mut from = lo;
            if rows.iter().any(|r| r.0 == row && r.1 <= c && c <= r.2) {
                for t in (prev_tick + 1)..=take {
                    if let Some(g) = at(t).filter(|g| g.grounded) {
                        if let Some((r, gc)) = feet_col(level, g, p) {
                            if r == row && gc >= lo && gc <= hi {
                                from = gc;
                                break;
                            }
                        }
                    }
                }
            }
            rows.push((row, from, hi, i));
            prev_tick = a.tick.max(take);
        }
        Owners { rows }
    }

    /// The action that owns the ground at `(row, col)`: of the regions covering it, the one
    /// that starts furthest right.
    fn owner(&self, row: i64, c: i64) -> Option<usize> {
        self.rows.iter().filter(|r| r.0 == row && r.1 <= c && c <= r.2).max_by_key(|r| (r.1, r.3)).map(|r| r.3)
    }
}

/// The tick a respawn's count-in starts: one bar before the checkpoint's beat (13 sec 4).
fn count_in_tick(song: &Song, cp_sample: i64, cp_tick: i64) -> i64 {
    let n = song.n();
    if n == 0 {
        return (cp_tick - 2 * mpe_core::TICK_HZ).max(0);
    }
    let b = song.beats.partition_point(|&x| x <= cp_sample).saturating_sub(1);
    let prev_down = (0..b).rev().find(|&i| song.downbeat.get(i).copied().unwrap_or(false));
    let start = match prev_down {
        Some(d) => song.beats[d],
        None => song.beats[b.saturating_sub(4)],
    };
    sample_to_tick(start).min(cp_tick).max(0)
}

/// What the player state needs besides itself: the level, physics, beats, golden path and
/// who owns which platform. Built once per level.
pub struct Ctx {
    pub level: Level,
    pub p: PhysicsProfile,
    pub song: Song,
    pub golden: Vec<Body>,
    owners: Owners,
    golden_jump: Vec<(i64, i64)>,
    pub assists: Assists,
}

impl Ctx {
    pub fn new(level: Level, p: PhysicsProfile, song: Song, golden: Vec<Body>, assists: Assists) -> Ctx {
        let owners = Owners::new(&level, &golden, &p);
        let golden_jump = if assists.auto_jump { jump_ticks(&level) } else { Vec::new() };
        Ctx { level, p, song, golden, owners, golden_jump, assists }
    }
}

/// What one step did, for the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stepped {
    Played,
    /// Count-in after a respawn: controls locked.
    CountIn,
    Died,
    Goal,
}

/// The mutable state of a run: small and `Clone`, so the runtime can keep one per tick for
/// rollback (13 sec 3.1). The run's events live outside it; `events_len` marks how many
/// belonged to this state.
#[derive(Debug, Clone)]
pub struct Player {
    pub body: Body,
    pub tick: i64,
    pub buttons: i64,
    pub locked_until: i64,
    last_press: Option<(i64, i64)>,
    stand: Option<usize>,
    took: bool,
    passed: Option<usize>,
    pub deaths: u32,
    pub cleared: bool,
    pub play_ticks: u64,
    pub events_len: usize,
    /// After a death: waiting for the next attempt's first event.
    pub awaiting_attempt: bool,
}

impl Player {
    /// The action whose platform the player stands on, or last stood on while in the air: a
    /// press is judged against it (12 sec 3), so the beat cue shows its section's grid.
    pub fn standing_on(&self) -> Option<usize> {
        self.stand
    }

    pub fn new(cx: &Ctx) -> Player {
        let b = cx.level.spawn_body();
        let stand =
            if b.grounded { feet_col(&cx.level, &b, &cx.p).and_then(|(r, c)| cx.owners.owner(r, c)) } else { None };
        Player {
            body: b,
            tick: cx.level.start_tick,
            buttons: 0,
            locked_until: i64::MIN,
            last_press: None,
            stand,
            took: false,
            passed: None,
            deaths: 0,
            cleared: false,
            play_ticks: 0,
            events_len: 0,
            awaiting_attempt: false,
        }
    }

    /// Applies a button event (`[tick, sub_tick_us, buttons]`) at the current tick.
    pub fn apply(&mut self, e: [i64; 3]) {
        let jump_now = e[2] & JUMP != 0;
        if jump_now && self.buttons & JUMP == 0 {
            self.last_press = Some((e[0], tick_us(e[0]) + e[1]));
        }
        self.buttons = e[2] & (LEFT | RIGHT | JUMP);
        if e[2] & ATTEMPT != 0 {
            self.awaiting_attempt = false;
        }
    }

    fn input(&mut self, cx: &Ctx) -> Input {
        let mut jump = self.buttons & JUMP != 0;
        if cx.assists.auto_jump {
            let t = self.tick;
            jump = cx
                .golden_jump
                .binary_search_by(|&(a, z)| {
                    if z <= t {
                        std::cmp::Ordering::Less
                    } else if a > t {
                        std::cmp::Ordering::Greater
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .is_ok();
            if jump && !self.body.prev_jump_held {
                self.last_press = Some((t, tick_us(t)));
            }
        }
        Input { left: self.buttons & LEFT != 0, right: self.buttons & RIGHT != 0, jump }
    }

    /// Advances one tick, pushing what judging needs onto `out`.
    pub fn step(&mut self, cx: &Ctx, out: &mut Vec<RunEvent>, trace: Option<&mut Vec<[i64; 7]>>) -> Stepped {
        let (level, p) = (&cx.level, &cx.p);
        let world = GridWorld::new(&level.grid);
        let inp = self.input(cx);
        self.play_ticks += 1;
        if self.tick < self.locked_until {
            self.tick += 1;
            if self.tick == self.locked_until {
                self.body.prev_jump_held = inp.jump;
                if inp.right {
                    self.body.vx = p.run_speed;
                }
            }
            self.events_len = out.len();
            return Stepped::CountIn;
        }
        let before = self.body;
        step(&mut self.body, p, &world, inp);
        self.tick += 1;
        let b = self.body;
        if let Some(t) = trace {
            t.push([self.tick, b.x, b.y, b.vx as i64, b.vy as i64, b.grounded as i64, b.dead as i64]);
        }
        // A jump: rising now, not before, and it left the ground (or coyote time).
        if b.vy > 0 && before.vy <= 0 && !before.dead && (before.grounded || before.coyote > 0) {
            if let (Some(a), false) = (self.stand, self.took) {
                let (pt, pu) = self.last_press.unwrap_or((self.tick - 1, tick_us(self.tick - 1)));
                out.push(RunEvent::Takeoff { action: a, press_tick: pt, press_us: pu });
            }
            self.took = true;
        }
        if b.grounded && !b.dead {
            let o = feet_col(level, &b, p).and_then(|(r, c)| cx.owners.owner(r, c));
            if o != self.stand {
                if let (Some(a), false) = (self.stand, self.took) {
                    out.push(RunEvent::Left { action: a });
                }
                self.stand = o;
                self.took = false;
            }
            for (i, c) in level.checkpoints.iter().enumerate() {
                if b.x >= c.tx * U && self.passed.is_none_or(|q| q < i) {
                    self.passed = Some(i);
                }
            }
        }
        // A step that kills is a death even when it also crosses the goal, as in the generator's
        // verifier (SPEC-NOTES 57af).
        if b.dead {
            self.respawn(cx, out);
            self.events_len = out.len();
            return Stepped::Died;
        }
        if level.at_goal(&b, p) {
            self.cleared = true;
            self.events_len = out.len();
            return Stepped::Goal;
        }
        self.events_len = out.len();
        Stepped::Played
    }

    /// Death: back to the last checkpoint passed with a one-bar count-in (13 sec 4).
    fn respawn(&mut self, cx: &Ctx, out: &mut Vec<RunEvent>) {
        let level = &cx.level;
        self.deaths += 1;
        if let (Some(a), false) = (self.stand, self.took) {
            out.push(RunEvent::Left { action: a });
        }
        let (cp_tick, cp_sample, pos) = match self.passed {
            Some(i) => {
                let c = &level.checkpoints[i];
                (c.tick, c.sample, Some((c.tx, c.ty)))
            }
            None => (level.start_tick, i64::MIN, None),
        };
        out.push(RunEvent::Respawn { tick: self.tick, checkpoint_tick: cp_tick });
        let g = cx.golden.get((cp_tick - level.start_tick).max(0) as usize).copied();
        let mut b = match (pos, g) {
            (None, _) => level.spawn_body(),
            (Some((_, ty)), Some(g)) if g.grounded && !g.dead && g.y == ty * U => g,
            (Some((tx, ty)), _) => Body::new(tx * U, ty * U, true),
        };
        b.vx = 0;
        b.prev_jump_held = true;
        self.body = b;
        self.tick = if pos.is_some() { count_in_tick(&cx.song, cp_sample, cp_tick) } else { level.start_tick };
        self.locked_until = cp_tick;
        self.stand = feet_col(level, &b, &cx.p).and_then(|(r, c)| cx.owners.owner(r, c));
        self.took = false;
        self.last_press = None;
        self.awaiting_attempt = true;
    }

    /// Where the count-in started and control returns, if the last step respawned.
    pub fn respawn_ticks(&self) -> (i64, i64) {
        (self.tick, self.locked_until)
    }
}

/// The most ticks one run plays: four hours, the simulation budget (12 sec 5, SPEC-NOTES 57m).
pub const MAX_PLAY_TICKS: u64 = 4 * 3600 * mpe_core::TICK_HZ as u64;

/// Plays `events` (`[tick, sub_tick_us, buttons]`, in play order) on `level`. Stops at the
/// goal, after `play_ticks` ticks if given, else 30 s of song time after the last event and
/// the last landing; never after more than `MAX_PLAY_TICKS`.
#[allow(clippy::too_many_arguments)]
pub fn play(
    level: &Level,
    p: &PhysicsProfile,
    song: &Song,
    events: &[[i64; 3]],
    play_ticks: Option<u64>,
    assists: Assists,
    golden: &[Body],
    want_trace: bool,
) -> Run {
    let cx = Ctx::new(level.clone(), *p, song.clone(), golden.to_vec(), assists);
    let mut pl = Player::new(&cx);
    let mut out = Vec::new();
    let mut trace = Vec::new();
    let mut ptr = 0usize;
    let limit = play_ticks.map_or(MAX_PLAY_TICKS, |n| n.min(MAX_PLAY_TICKS));
    let level_end = level.actions.iter().map(|a| a.land_tick).max().unwrap_or(level.start_tick);
    let tail = 30 * mpe_core::TICK_HZ;
    while pl.play_ticks < limit {
        if play_ticks.is_none() && ptr >= events.len() {
            let last = events.last().map(|e| e[0]).unwrap_or(level.start_tick).max(level_end);
            if pl.tick > last + tail {
                break;
            }
        }
        if pl.awaiting_attempt {
            // Drop what is left of the old attempt, then take the new attempt's marker.
            while ptr < events.len() && events[ptr][2] & ATTEMPT == 0 {
                ptr += 1;
            }
            if ptr < events.len() {
                pl.apply(events[ptr]);
                ptr += 1;
            }
            pl.awaiting_attempt = false;
        }
        while ptr < events.len() && events[ptr][0] <= pl.tick && events[ptr][2] & ATTEMPT == 0 {
            pl.apply(events[ptr]);
            ptr += 1;
        }
        let r = pl.step(&cx, &mut out, if want_trace { Some(&mut trace) } else { None });
        if r == Stepped::Goal || pl.deaths > 10_000 {
            break;
        }
    }
    Run { events: out, deaths: pl.deaths, cleared: pl.cleared, tick: pl.tick, play_ticks: pl.play_ticks, trace }
}

/// `[from, to)` tick ranges in which the golden path holds jump.
fn jump_ticks(level: &Level) -> Vec<(i64, i64)> {
    let mut v: Vec<(i64, i64)> = Vec::new();
    for a in level.actions.iter().filter(|a| a.jump) {
        let (s, e) = (a.tick, a.tick + a.hold);
        match v.last_mut() {
            Some(l) if s <= l.1 => l.1 = l.1.max(e),
            _ => v.push((s, e)),
        }
    }
    v
}
