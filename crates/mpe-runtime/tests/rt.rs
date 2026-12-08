//! RT-01, 02, 04, 05, 06, 07 (spec 15): the runtime driven by a simulated audio clock and
//! display. RT-03 (chunk seams) is tested in JS (tools/web/rt03-chunks.test.mjs); RT-08 (frame
//! CPU on reference devices) needs the devices and is reported, not tested here.

use mpe_gen::plan::Song;
use mpe_physics::PhysicsProfile;
use mpe_runtime::{LoopMap, Session, Timeline};
use mpe_score::{play, score, tick_sub, tick_us, Assists, Level, Run, RunEvent, JUMP, RIGHT};
use serde_json::Value;

fn fixture(n: &str) -> Value {
    let p = format!("{}/../../corpus/fixtures/{n}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

struct Fx {
    level: Value,
    beats: Value,
    p: PhysicsProfile,
}

fn fx(d: u8) -> Fx {
    let fixtures: Vec<(String, Value)> = ["beats_click_120", "structure_ABABCB", "physics_default"]
        .iter()
        .map(|n| (n.to_string(), fixture(n)))
        .collect();
    let (_, lv) = mpe_gen::selftest::fixture_levels(&fixtures, d..=d).remove(0);
    Fx {
        level: lv.unwrap().0,
        beats: fixture("beats_click_120"),
        p: PhysicsProfile::from_artifact(&fixture("physics_default")).unwrap(),
    }
}

impl Fx {
    fn l(&self) -> Level {
        Level::from_json(&self.level).unwrap()
    }
    fn song(&self) -> Song {
        Song::from_beats(&self.beats)
    }
    fn session(&self) -> Session {
        Session::new(self.l(), self.p, self.song(), Assists::default()).with_trace()
    }
    /// The reference: the same events fed straight to the simulation, on time.
    fn reference(&self, events: &[[i64; 3]]) -> Run {
        let l = self.l();
        play(&l, &self.p, &self.song(), events, None, Assists::default(), &l.golden_trace(&self.p), true)
    }
}

fn tick_of(us: i64) -> i64 {
    tick_sub(us).0
}

/// A display at `hz` refreshing against an audio clock that starts at context time 0.
struct Display {
    hz: i64,
    frame: i64,
    /// Context time skipped by stalls and pauses so far.
    shift: i64,
}

impl Display {
    fn new(hz: i64) -> Display {
        Display { hz, frame: 0, shift: 0 }
    }
    fn ctx(&self) -> i64 {
        self.frame * 1_000_000 / self.hz + self.shift
    }
    fn next(&mut self) {
        self.frame += 1;
    }
}

/// Input queued for delivery at a heard song time later than its own.
struct Feed {
    events: Vec<([i64; 3], i64)>,
    next: usize,
}

impl Feed {
    fn new(events: &[[i64; 3]], delay_us: impl Fn(usize) -> i64) -> Feed {
        Feed {
            events: events.iter().enumerate().map(|(i, e)| (*e, tick_us(e[0]) + e[1] + delay_us(i))).collect(),
            next: 0,
        }
    }
    fn deliver(&mut self, s: &mut Session, heard: i64) {
        while self.next < self.events.len() && self.events[self.next].1 <= heard {
            s.input_at(self.events[self.next].0);
            self.next += 1;
        }
    }
}

/// One frame: apply queued inputs, step to the heard tick, resync if behind (13 sec 3).
fn frame(s: &mut Session, tl: &mut Timeline, d: &Display, feed: &mut Feed) -> mpe_runtime::Advance {
    let heard = tl.heard_us(d.ctx());
    feed.deliver(s, heard);
    let mut a = s.advance_to(tick_of(heard));
    if a.behind {
        // Pause the audio, catch up without rendering, resume where the audio stopped.
        let at = tl.pause(d.ctx());
        let more = s.catch_up(tick_of(at));
        a.steps += more.steps;
        a.died = a.died.or(more.died);
        a.goal |= more.goal;
        tl.resume(d.ctx());
    }
    a
}

fn start(tl: &mut Timeline, l: &Level) {
    tl.start(0, tick_us(l.start_tick));
}

fn assert_same_trace(a: &[[i64; 7]], b: &[[i64; 7]]) {
    assert_eq!(a.len(), b.len(), "trace length");
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x, y, "trace differs at entry {i}");
    }
}

/// Runs `events` with each one delivered `delay_us(i)` after its own time; returns the
/// session once it reaches the goal.
fn run_delivered(f: &Fx, events: &[[i64; 3]], hz: i64, delay_us: impl Fn(usize) -> i64) -> Session {
    let l = f.l();
    let mut s = f.session();
    let mut tl = Timeline::new(1000, 0);
    start(&mut tl, &l);
    let mut d = Display::new(hz);
    let mut feed = Feed::new(events, delay_us);
    while !s.done() && d.frame < hz * 600 {
        frame(&mut s, &mut tl, &d, &mut feed);
        d.next();
    }
    assert!(s.done(), "reached the goal");
    s
}

#[test]
fn rt01_tick_tracks_song_time_for_ten_minutes() {
    let f = fx(3);
    for hz in [60, 120] {
        let l = f.l();
        let mut s = Session::new(l.clone(), f.p, f.song(), Assists::default());
        let mut tl = Timeline::new(1000, 0);
        start(&mut tl, &l);
        let mut d = Display::new(hz);
        let mut feed = Feed::new(&[], |_| 0);
        let frames = hz * 600;
        let mut max_steps = 0;
        while d.frame <= frames {
            let a = frame(&mut s, &mut tl, &d, &mut feed);
            assert!(!a.behind);
            max_steps = max_steps.max(a.steps);
            let want = tick_of(tl.heard_us(d.ctx()));
            assert_eq!(s.tick(), want, "{hz} Hz, frame {}", d.frame);
            d.next();
        }
        assert_eq!(s.tick() - l.start_tick, 600 * 240, "{hz} Hz: drift 0 over 10 minutes");
        assert!(i64::from(max_steps) <= 240 / hz + 1, "{hz} Hz: {max_steps} steps in one frame");
    }
}

#[test]
fn rt02_late_events_give_the_on_time_trace() {
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    let want = f.reference(&golden);
    assert!(want.cleared);
    for (name, delay) in [
        ("on time", Box::new(|_: usize| 0i64) as Box<dyn Fn(usize) -> i64>),
        ("10 ms", Box::new(|_| 10_000)),
        ("200 ms", Box::new(|_| 200_000)),
        ("10-200 ms mixed", Box::new(|i| 10_000 + (i as i64 * 37_013) % 190_001)),
    ] {
        for hz in [60, 120] {
            let s = run_delivered(&f, &golden, hz, delay.as_ref());
            assert_same_trace(s.trace.as_ref().unwrap(), &want.trace);
            assert_eq!(s.late_events, 0, "{name}");
            assert_eq!(s.replay().events, golden, "{name}: the replay holds the triples consumed");
            assert_eq!(s.report(), score(&l, &f.song(), &want, Assists::default()), "{name} at {hz} Hz");
            if name != "on time" {
                assert!(s.rollbacks > 0, "{name}: late events rolled back");
            }
        }
    }
}

#[test]
fn rt02_events_older_than_250_ms_act_at_the_oldest_kept_tick() {
    let f = fx(3);
    let l = f.l();
    let mut s = f.session();
    s.catch_up(l.start_tick + 200);
    // Hold right from 300 ms ago: kept ticks reach back 60, so it acts 60 ticks ago.
    s.input_at([l.start_tick + 200 - 72, 0, RIGHT]);
    assert_eq!(s.late_events, 1);
    assert_eq!(s.replay().events, vec![[l.start_tick + 140, 0, RIGHT]]);
    assert_eq!(s.replay_json()["late_events"], 1);
}

#[test]
fn rt02_song_time_input_maps_to_tick_and_sub_tick() {
    let f = fx(3);
    let l = f.l();
    let mut s = f.session();
    let t = l.start_tick + 10;
    s.input(tick_us(t) + 1234, RIGHT);
    s.advance_to(t + 5);
    assert_eq!(s.replay().events, vec![[t, 1234, RIGHT]]);
}

#[test]
fn rt04_pause_and_resume() {
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    let want = f.reference(&golden);
    let mut s = f.session();
    let mut tl = Timeline::new(1000, 0);
    start(&mut tl, &l);
    let mut d = Display::new(60);
    let mut feed = Feed::new(&golden, |_| 25_000);
    let mut paused = 0;
    while !s.done() && d.frame < 60 * 600 {
        if d.frame > 0 && d.frame % 997 == 0 {
            // Pause for 5 s mid-run: the frames stop, the audio stops.
            let at = tl.pause(d.ctx());
            let tick = s.tick();
            d.shift += 5_000_000 + 1;
            tl.resume(d.ctx());
            assert_eq!(tl.song_us(d.ctx()), at, "song time continuous");
            assert_eq!(s.tick(), tick);
            paused += 1;
        }
        frame(&mut s, &mut tl, &d, &mut feed);
        d.next();
    }
    assert!(paused >= 3);
    let tr = s.trace.as_ref().unwrap();
    assert!(tr.windows(2).all(|w| w[1][0] == w[0][0] + 1), "no tick skipped");
    assert_same_trace(tr, &want.trace);
}

#[test]
fn rt05_respawn_count_in_then_back_on_the_golden_path() {
    let f = fx(3);
    let l = f.l();
    let song = f.song();
    let g = l.golden_events(&song);
    let golden = l.golden_trace(&f.p);
    // Follow the golden path but skip a gap jump after the first checkpoint, so that it dies.
    let cp0 = l.checkpoints.first().map(|c| c.tick).unwrap_or(l.start_tick);
    let gaps: Vec<usize> = (0..l.actions.len())
        .filter(|&i| f.level["actions"][i]["verb"] == "gap" && l.actions[i].tick > cp0 + 240)
        .collect();
    let mut found = None;
    for &gi in &gaps {
        let t = l.actions[gi].tick;
        let ev: Vec<[i64; 3]> = g.iter().copied().filter(|e| e[0] < t).chain([[t, 0, RIGHT]]).collect();
        let probe =
            play(&l, &f.p, &song, &ev, Some((t - l.start_tick + 2400) as u64), Assists::default(), &golden, false);
        if probe.events.iter().any(|e| matches!(e, RunEvent::Respawn { .. })) {
            found = Some(ev);
            break;
        }
    }
    let first = found.expect("skipping a gap jump kills");

    let mut s = f.session();
    let mut tl = Timeline::new(1000, 0);
    start(&mut tl, &l);
    let mut d = Display::new(60);
    let mut feed = Feed::new(&first, |_| 30_000);
    let mut respawn = None;
    while respawn.is_none() && d.frame < 60 * 600 {
        let a = frame(&mut s, &mut tl, &d, &mut feed);
        respawn = a.died;
        d.next();
    }
    let (count_in, cp) = respawn.expect("died");
    assert!(s.waiting_for_respawn());
    assert!(l.checkpoints.iter().any(|c| c.tick == cp), "respawned at a checkpoint");
    // One bar (4 beats at 120 BPM) before the checkpoint.
    assert_eq!(cp - count_in, 480);
    let c = l.checkpoints.iter().find(|c| c.tick == cp).unwrap();
    let bar = 4 * 22_050 / 2;
    assert!(song.beats.contains(&(c.sample - bar)), "count-in starts on the beat a bar before");

    // A press during the fade waits for the count-in.
    s.input_at([s.tick() + 100, 0, RIGHT]);
    // Fade 300 ms, seek the audio to the count-in and play.
    d.shift += 300_000;
    tl.start(d.ctx(), tick_us(count_in));
    s.respawned();
    let rest: Vec<[i64; 3]> = g.iter().copied().filter(|e| e[0] >= cp).collect();
    let mut feed = Feed::new(&rest, |_| 30_000);
    let mut locked_seen = false;
    while !s.done() && d.frame < 60 * 600 {
        let before = s.tick();
        frame(&mut s, &mut tl, &d, &mut feed);
        if before < cp {
            assert!(s.tick() <= cp || !s.locked());
            locked_seen |= s.locked();
        }
        d.next();
    }
    assert!(locked_seen, "controls locked during the count-in");
    assert!(s.done() && s.player().deaths == 1);
    // From the checkpoint on, the player is on the golden path.
    let tr = s.trace.as_ref().unwrap();
    // The second attempt's first step after the count-in (the count-in itself draws no trace).
    let k = tr.iter().rposition(|e| e[0] == cp + 1).unwrap();
    assert!(tr[..k].iter().any(|e| e[6] == 1), "the first attempt died before it");
    assert!(tr.len() - k > 240);
    for e in &tr[k..] {
        let gb = golden[(e[0] - l.start_tick) as usize];
        assert_eq!([e[1], e[2], e[3], e[4]], [gb.x, gb.y, gb.vx as i64, gb.vy as i64], "tick {}", e[0]);
    }
    // The replay reproduces the run, death included.
    let r = mpe_score::score_replay(&f.level, &f.beats, &f.p, &s.replay()).unwrap();
    assert_eq!(r, s.report());
    assert_eq!(r["deaths"], 1);
}

/// 13 sec 3.1 and 4: a late input that kills the player while the runtime re-simulates still
/// comes back from the next frame as a death, so the shell fades and respawns instead of
/// playing on while the session waits for a respawn that never comes.
#[test]
fn rt05_death_found_in_a_rollback_is_reported_by_the_next_frame() {
    let f = fx(4);
    let l = f.l();
    let g = l.golden_events(&f.song());
    // Play the golden path to 59 ticks past a jump press, then learn (late) that the press was
    // let go within the same tick. Find a jump whose loss kills inside the rollback window.
    let mut found = None;
    for e in g.iter().filter(|e| e[2] & JUMP != 0) {
        let mut s = f.session();
        for x in &g {
            s.input_at(*x);
        }
        let a = s.catch_up(e[0] + 59);
        assert!(a.died.is_none() && !s.waiting_for_respawn(), "the golden path survives");
        assert!(s.input_at([e[0], 0, e[2] & !JUMP]), "applied by rolling back");
        if s.waiting_for_respawn() {
            found = Some((s, e[0]));
            break;
        }
    }
    let (mut s, t) = found.expect("losing some jump kills within 250 ms");
    let a = s.advance_to(t + 60);
    assert_eq!(a.steps, 0, "no steps while waiting for the respawn");
    assert!(!a.behind);
    let (count_in, cp) = a.died.expect("the next frame reports the death");
    assert_eq!((count_in, cp), s.player().respawn_ticks());
    assert_eq!(s.tick(), count_in);
    assert_eq!(s.advance_to(t + 120).died, None, "reported once");

    // Fade, count in, and finish on the golden path from the checkpoint.
    s.respawned();
    for e in g.iter().filter(|e| e[0] >= cp) {
        s.input_at(*e);
    }
    s.catch_up(g.last().unwrap()[0] + 60 * 240);
    assert!(s.done() && s.player().deaths == 1);
    let r = mpe_score::score_replay(&f.level, &f.beats, &f.p, &s.replay()).unwrap();
    assert_eq!(r, s.report());
    assert_eq!(r["deaths"], 1);
}

#[test]
fn rt06_stalled_tab_resyncs() {
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    let want = f.reference(&golden);
    let mut s = f.session();
    let mut tl = Timeline::new(1000, 0);
    start(&mut tl, &l);
    let mut d = Display::new(60);
    let mut feed = Feed::new(&golden, |_| 20_000);
    let mut stalls = 0;
    while !s.done() && d.frame < 60 * 600 {
        if d.frame > 0 && d.frame % 1500 == 0 {
            d.shift += 2_000_000; // a 2 s block: no frames run
            stalls += 1;
            let a = frame(&mut s, &mut tl, &d, &mut feed);
            assert!(a.steps >= 480, "caught up {} steps", a.steps);
            if !s.done() {
                assert_eq!(s.tick(), tick_of(tl.heard_us(d.ctx())), "in step after the resync");
            }
        } else {
            frame(&mut s, &mut tl, &d, &mut feed);
        }
        d.next();
    }
    assert!(stalls >= 2);
    assert_same_trace(s.trace.as_ref().unwrap(), &want.trace);
    assert_eq!(s.late_events, 0);
}

#[test]
fn rt07_loop_last_phrase_is_seamless() {
    let lp = LoopMap::new(170_000_000, 186_000_000).unwrap();
    let mut prev = lp.audio_us(lp.end_us - 1);
    assert_eq!(prev, lp.end_us - 1);
    let mut seams = 0;
    for t in (lp.end_us..lp.end_us + 3 * lp.len_us() + 5).step_by(997) {
        let a = lp.audio_us(t);
        assert!((lp.loop_start_us..lp.end_us).contains(&a));
        let (o, i) = lp.fade(t);
        assert_eq!(o + i, 1000);
        if a < prev {
            seams += 1;
            assert!(a - lp.loop_start_us < 997, "jumps back to the loop start");
        } else {
            assert!(a - prev == 997 || t == lp.end_us);
        }
        prev = a;
    }
    assert_eq!(seams, 3);
    assert_eq!(lp.audio_us(lp.end_us), lp.loop_start_us);
    assert_eq!(lp.next_seam(lp.end_us + 1), lp.end_us + lp.len_us());
    assert_eq!(lp.fade(lp.end_us + 25_000), (500, 500));
    assert_eq!(lp.fade(lp.end_us + 50_000), (0, 1000));
    // The loop is the last phrase that is at least 4 s long.
    let lp = LoopMap::last_phrase(&[0, 60_000_000, 120_000_000, 184_000_000], 186_000_000).unwrap();
    assert_eq!(lp.loop_start_us, 120_000_000);

    // The game keeps running in extended song time past the audio end until the goal.
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    let s = run_delivered(&f, &golden, 60, |_| 0);
    assert!(s.done());
}

#[test]
fn rt_speed_assist_changes_the_rate_without_a_jump() {
    let mut tl = Timeline::new(1000, 40_000);
    tl.start(1_000_000, 0);
    assert_eq!(tl.heard_us(2_000_000), 960_000);
    tl.set_rate(2_000_000, 750);
    assert_eq!(tl.song_us(2_000_000), 1_000_000);
    assert_eq!(tl.song_us(3_000_000), 1_750_000);
    assert_eq!(tl.ctx_at(1_750_000), Some(3_000_000));
}
