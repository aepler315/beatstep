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

/// The click fixture's level at difficulty `d` with generation salt `salt`.
fn fx_salt(d: u8, salt: u32) -> Fx {
    let (beats, st, phys) = (fixture("beats_click_120"), fixture("structure_ABABCB"), fixture("physics_default"));
    let p = PhysicsProfile::from_artifact(&phys).unwrap();
    let pid = p.id();
    let rules = mpe_gen::TileRules::default_for(&pid);
    let (bid, sid) = (beats["id"].as_str().unwrap().to_string(), st["id"].as_str().unwrap().to_string());
    let out = mpe_gen::generate(&mpe_gen::GenInput {
        beats: &beats,
        beats_id: &bid,
        structure: &st,
        structure_id: &sid,
        override_id: None,
        physics: &p,
        physics_id: &pid,
        rules: &rules,
        params: &mpe_gen::GenParams::with(d, salt),
        check_softlocks: true,
        transfer: None,
    });
    Fx { level: out.value.unwrap().level, beats, p }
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

/// `f`'s level with spikes on the ground under the flat jump pressed at `press`, where the golden
/// body is at least a tile above them, or `None` when the jump is not flat or leaves no room.
fn spikes_under_jump(f: &Fx, press: i64) -> Option<Fx> {
    use mpe_core::grid::{EMPTY, HAZARD, SOLID};
    use mpe_physics::sim::col;
    let l = f.l();
    let tr = l.golden_trace(&f.p);
    let at = |t: i64| tr.get((t - l.start_tick) as usize).copied();
    let b0 = at(press)?;
    let row = col(b0.y); // the row the runner stands in
                         // the ticks in the air until the golden body is back at the takeoff height
    let mut air = Vec::new();
    let mut t = press + 1;
    loop {
        let b = at(t)?;
        if b.y < b0.y {
            return None; // lands lower: not flat
        }
        if b.y == b0.y && t > press + 1 {
            break;
        }
        air.push(b);
        t += 1;
    }
    let w = f.p.hitbox_w as i64;
    let (c_first, c_last) = (col(b0.x + w - 1) + 1, col(at(t)?.x) - 1);
    let mut grid = l.grid.clone();
    let mut placed = 0;
    for c in c_first..=c_last {
        let over: Vec<_> = air.iter().filter(|b| col(b.x) <= c && c <= col(b.x + w - 1)).collect();
        let high = !over.is_empty() && over.iter().all(|b| col(b.y) > row);
        if high && grid.get(c, row) == EMPTY && grid.get(c, row - 1) == SOLID {
            grid.set(c, row, HAZARD);
            placed += 1;
        }
    }
    if placed < 2 {
        return None;
    }
    let mut level = f.level.clone();
    level["grid"]["rle"] = Value::from(grid.encode_rle());
    Some(Fx { level, beats: f.beats.clone(), p: f.p })
}

/// 13 sec 3.1 and 4: a late input that kills the player while the runtime re-simulates still
/// comes back from the next frame as a death, so the shell fades and respawns instead of
/// playing on while the session waits for a respawn that never comes.
#[test]
fn rt05_death_found_in_a_rollback_is_reported_by_the_next_frame() {
    // Play the golden path to 59 ticks past a jump press, then learn (late) that the press was
    // let go within the same tick. Generated levels make even a one-tick hop clear most of
    // their obstacles once a buffered press is accounted for (SPEC-NOTES 34o), so the test puts
    // spikes on the ground under a flat jump's arc: the golden path clears them, the one-tick
    // hop runs into them inside the rollback window.
    let mut found = None;
    'levels: for d in [4, 5, 3] {
        let base = fx(d);
        let g = base.l().golden_events(&base.song());
        for e in g.iter().copied().filter(|e| e[2] & JUMP != 0) {
            let Some(f) = spikes_under_jump(&base, e[0]) else { continue };
            let mut s = f.session();
            for x in &g {
                s.input_at(*x);
            }
            let a = s.catch_up(e[0] + 59);
            assert!(a.died.is_none() && !s.waiting_for_respawn(), "the golden path clears the spikes");
            assert!(s.input_at([e[0], 0, e[2] & !JUMP]), "applied by rolling back");
            if s.waiting_for_respawn() {
                found = Some((f, g, s, e[0]));
                break 'levels;
            }
        }
    }
    let (f, g, mut s, t) = found.expect("losing some jump kills within 250 ms");
    // The death moved the tick back to the checkpoint; the step count still only counts steps.
    assert!(s.resimulated_ticks <= 60, "{} re-simulated ticks for a 59-tick rollback", s.resimulated_ticks);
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

#[test]
fn rt_on_beat_press_as_heard_is_perfect_at_practice_speed() {
    // The shell's clock (12 sec 1): a press is stamped through getOutputTimestamp with the
    // context time of the sample at the speakers plus the output latency, and the timeline
    // takes latency and audio offset back off in context time (SPEC-NOTES 57d). A press made
    // as each golden press is heard must land on it, at 50 % as at 100 %, with 200 ms latency.
    const LAT: i64 = 200_000;
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    for rate in [500, 1000] {
        let assists = Assists { speed_permille: rate, ..Assists::default() };
        let mut s = Session::new(l.clone(), f.p, f.song(), assists);
        let mut tl = Timeline::new(rate, LAT);
        start(&mut tl, &l);
        // the sample for song time g is sent at ctx_at(g) and reaches the ear LAT later
        let stamps: Vec<i64> = golden.iter().map(|e| tl.ctx_at(tick_us(e[0]) + e[1]).unwrap() + LAT).collect();
        for (e, &c) in golden.iter().zip(&stamps) {
            assert_eq!(tl.heard_us(c), tick_us(e[0]) + e[1], "{rate}: heard as pressed");
        }
        let mut d = Display::new(60);
        let mut next = 0;
        while !s.done() && d.frame < 60 * 1200 {
            while next < golden.len() && stamps[next] <= d.ctx() {
                s.input(tl.heard_us(stamps[next]), golden[next][2]);
                next += 1;
            }
            let a = s.advance_to(tick_of(tl.heard_us(d.ctx())));
            assert!(a.died.is_none() && !a.behind, "{rate}: frame {}", d.frame);
            d.next();
        }
        assert!(s.done(), "{rate}: reached the goal");
        assert_eq!(s.replay().events, golden, "{rate}: presses at the golden song times");
        let r = s.report();
        let judged = r["judgments"].as_array().unwrap().len() as u64;
        assert!(judged > 0);
        assert_eq!(r["counts"]["perfect"], judged, "{rate}: {}", r["counts"]);
    }
    // While paused the time heard holds where the clock left off: the offset through the rate.
    let mut tl = Timeline::new(500, LAT);
    tl.start(0, 0);
    let heard = tl.heard_us(2_000_000);
    assert_eq!(heard, 900_000);
    tl.pause(2_000_000);
    assert_eq!(tl.heard_us(0), heard);
}

/// Plays `events`, each delivered `delay_us(i)` late, for up to `frames` frames at 60 Hz or
/// until the goal; a death fades 300 ms and counts in (13 sec 4). `each` sees every frame.
fn drive(
    f: &Fx,
    events: &[[i64; 3]],
    frames: i64,
    delay_us: impl Fn(usize) -> i64,
    mut each: impl FnMut(&Session, &Timeline, &Display),
) -> Session {
    let l = f.l();
    let mut s = f.session();
    let mut tl = Timeline::new(1000, 0);
    start(&mut tl, &l);
    let mut d = Display::new(60);
    let mut feed = Feed::new(events, delay_us);
    let mut respawn_at = None;
    while !s.done() && d.frame < frames {
        if respawn_at.is_some_and(|t| d.ctx() >= t) {
            tl.start(d.ctx(), tick_us(s.tick()));
            s.respawned();
            respawn_at = None;
        }
        if respawn_at.is_none() && frame(&mut s, &mut tl, &d, &mut feed).died.is_some() {
            tl.pause(d.ctx());
            respawn_at = Some(d.ctx() + 300_000);
        }
        each(&s, &tl, &d);
        d.next();
    }
    s
}

fn same_run(a: &Session, b: &Session, what: &str) {
    assert_eq!(a.replay_json(), b.replay_json(), "{what}: replay");
    assert_eq!(a.report(), b.report(), "{what}: score");
    assert_same_trace(a.trace.as_ref().unwrap(), b.trace.as_ref().unwrap());
    let (p, q) = (a.player(), b.player());
    assert_eq!(
        (p.body, p.tick, p.deaths, p.cleared, p.play_ticks),
        (q.body, q.tick, q.deaths, q.cleared, q.play_ticks)
    );
    assert_eq!((a.rollbacks, a.resimulated_ticks, a.late_events), (b.rollbacks, b.resimulated_ticks, b.late_events));
}

/// The golden path up to a gap jump, then right held without jumping: it dies at the gap.
fn dying_events(f: &Fx) -> Vec<[i64; 3]> {
    let l = f.l();
    let song = f.song();
    let golden = l.golden_events(&song);
    let gt = l.golden_trace(&f.p);
    (0..l.actions.len())
        .filter(|&i| f.level["actions"][i]["verb"] == "gap")
        .map(|i| {
            let t = l.actions[i].tick;
            golden.iter().copied().filter(|e| e[0] < t).chain([[t, 0, RIGHT]]).collect::<Vec<_>>()
        })
        .find(|ev| play(&l, &f.p, &song, ev, Some(24_000), Assists::default(), &gt, false).deaths > 0)
        .expect("skipping a gap jump kills")
}

/// 12 sec 5, 13 sec 3: drawing the state at heard + visual offset changes nothing of the run.
#[test]
fn rt_visual_offset_state_is_visual_only() {
    let f = fx(3);
    let l = f.l();
    let song = f.song();
    let golden = l.golden_events(&song);
    // A run that clears with late inputs (rollbacks), and one that keeps dying at a gap.
    let dying = dying_events(&f);
    let mixed = |i: usize| 10_000 + (i as i64 * 37_013) % 190_001;
    for (name, events) in [("clears", &golden), ("dies", &dying)] {
        let plain = drive(&f, events, 60 * 240, mixed, |_, _, _| {});
        assert!(plain.done() || plain.player().deaths >= 1, "{name}");
        for off in [-1_000_000, -250_000, -100_000, -20_000, 0, 20_000, 100_000, 250_000, 1_000_000] {
            let mut drawn = 0i64;
            let sampled = drive(&f, events, 60 * 240, mixed, |s, tl, d| {
                let v = s.visual_state(tick_of((tl.heard_us(d.ctx()) + off).max(0)));
                if s.waiting_for_respawn() || off == 0 {
                    assert_eq!(v.body, s.player().body, "{name} {off}: the state itself");
                }
                assert!((v.tick - s.tick()).abs() <= 60, "{name} {off}: {} vs {}", v.tick, s.tick());
                drawn ^= v.body.x ^ v.tick;
            });
            assert_ne!(drawn, 0);
            same_run(&sampled, &plain, &format!("{name}, offset {off} µs"));
        }
    }
}

/// A negative offset reads the kept snapshots: the authoritative state at that tick within the
/// 60 kept ticks, the oldest kept one beyond them, the current state when none is kept.
#[test]
fn rt_visual_state_behind_is_the_snapshot() {
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    let fresh = f.session();
    assert_eq!(fresh.visual_state(l.start_tick - 100).body, fresh.player().body, "nothing kept yet");
    let mut checked = 0;
    let s = drive(
        &f,
        &golden,
        60 * 600,
        |i| (i as i64 * 7_919) % 120_000,
        |s, _, _| {
            let tr = s.trace.as_ref().unwrap();
            let now = s.tick();
            for k in [1, 12, 59, 60] {
                let t = now - k;
                if t <= l.start_tick {
                    continue;
                }
                // The trace holds the state after each step: entry `t − start − 1` is tick `t`.
                let e = tr[(t - l.start_tick - 1) as usize];
                assert_eq!(e[0], t);
                let v = s.visual_state(t);
                assert_eq!(v.tick, t);
                let b = v.body;
                assert_eq!([b.x, b.y, b.vx as i64, b.vy as i64, b.grounded as i64, b.dead as i64], e[1..], "tick {t}");
                checked += 1;
            }
            if now - 60 > l.start_tick {
                for far in [now - 61, now - 10_000, i64::MIN / 2] {
                    assert_eq!(s.visual_state(far).tick, now - 60, "clamped to the oldest kept tick");
                }
            }
        },
    );
    assert!(s.done() && checked > 1000);
}

/// A positive offset predicts on a copy: with the buttons held now and the events already
/// queued, exactly the state the simulation then reaches; at most 60 ticks ahead; stopped
/// before a death; the session itself untouched.
#[test]
fn rt_visual_state_ahead_is_a_prediction() {
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    for (name, events) in [
        ("golden, queued", golden.clone()),
        ("right held", vec![[l.start_tick, 0, RIGHT]]),
        ("dying, queued", dying_events(&f)),
    ] {
        let mut s = f.session();
        for e in &events {
            s.input_at(*e);
        }
        let mut preds = Vec::new();
        let mut t = l.start_tick;
        while !s.done() && !s.waiting_for_respawn() && t < l.start_tick + 240 * 240 {
            let (tick, replay) = (s.tick(), s.replay_json());
            for k in [1, 12, 47, 60, 61, 5_000] {
                // Where the prediction should get to: the target, at most 60 ticks ahead.
                preds.push(((t + k).min(t + 60), s.visual_state(t + k)));
            }
            assert_eq!((s.tick(), s.replay_json()), (tick, replay), "{name}: untouched");
            t += 37;
            s.catch_up(t);
        }
        let tr = s.trace.as_ref().unwrap();
        let last = tr.last().unwrap()[0];
        let mut stopped = 0;
        for (reach, v) in preds {
            assert!(v.tick <= reach, "{name}: {} past {reach}", v.tick);
            if v.tick > last {
                continue;
            }
            let at = (v.tick - l.start_tick - 1) as usize;
            let e = tr[at];
            assert_eq!(e[0], v.tick);
            let b = v.body;
            assert_eq!([b.x, b.y, b.vx as i64, b.vy as i64, b.grounded as i64, b.dead as i64], e[1..], "{name}");
            if v.tick < reach && !(s.done() && v.tick == last) {
                // Short of its target and not at the goal: the next tick dies.
                assert_eq!(tr[at + 1][6], 1, "{name}: stopped before a death at {}", tr[at + 1][0]);
                stopped += 1;
            }
        }
        if name == "dying, queued" {
            assert!(stopped > 0, "the prediction stops before the death");
        }
    }
}

/// 13 sec 5: a player who waits at the spawn until the audio has ended plays the whole level
/// while the last phrase loops. Presses are judged against the looped beats, the replay carries
/// the loop, and the checker rebuilds the same score; without the loop field it scores as before.
#[test]
fn rt07_presses_during_the_loop_are_judged_and_replayed() {
    let f = fx(3);
    let l = f.l();
    let song = f.song();
    // The fixture's audio ends at 96.5 s; the shell loops from the phrase at 88 s.
    let lp = LoopMap::new(88_000_000, 96_500_000).unwrap();
    // Wait 96.5 s (a whole number of beats), then play the golden path: every press is heard
    // during the loop, and on the 120 BPM grid the loop repeats.
    let wait = tick_of(lp.end_us);
    let events: Vec<[i64; 3]> = l.golden_events(&song).iter().map(|e| [e[0] + wait, e[1], e[2]]).collect();
    let mut s = f.session();
    s.set_loop(Some(lp));
    for e in &events {
        s.input_at(*e);
    }
    s.catch_up(events.last().unwrap()[0] + 60 * 240);
    assert!(s.done() && s.player().deaths == 0);
    let rep = s.report();
    let v = s.replay_json();
    assert_eq!(v["loop"], serde_json::json!({"loop_start_us": 88_000_000, "end_us": 96_500_000}));
    let back = mpe_score::Replay::from_json(&v).unwrap();
    assert_eq!(back.looped, Some(lp));
    assert_eq!(mpe_score::score_replay(&f.level, &f.beats, &f.p, &back).unwrap(), rep, "the checker agrees");
    let c = |r: &Value, g: &str| r["counts"][g].as_i64().unwrap();
    assert!(c(&rep, "perfect") > 0, "{}", rep["counts"]);
    assert!(c(&rep, "perfect") > 4 * (c(&rep, "off") + c(&rep, "good") + c(&rep, "great")), "{}", rep["counts"]);
    // Without the field, the replay scores as it always did: against the song's own beats only,
    // so every press after the audio's end is off.
    let mut old = v.clone();
    old.as_object_mut().unwrap().remove("loop");
    let old = mpe_score::Replay::from_json(&old).unwrap();
    let before = mpe_score::score_replay(&f.level, &f.beats, &f.p, &old).unwrap();
    let golden = l.golden_trace(&f.p);
    let run = play(&l, &f.p, &song, &events, old.play_ticks, Assists::default(), &golden, false);
    assert_eq!(before, score(&l, &song, &run, Assists::default()));
    assert_eq!(c(&before, "perfect") + c(&before, "great") + c(&before, "good"), 0, "{}", before["counts"]);
    assert_eq!(c(&before, "off"), c(&rep, "perfect") + c(&rep, "great") + c(&rep, "good") + c(&rep, "off"));
}

/// 13 sec 4.4: a key let go after the death's tick, but before the frame that reports the death,
/// stays let go for the next attempt instead of being dropped with the old attempt's queue.
#[test]
fn a_release_queued_after_a_death_holds_across_the_respawn() {
    // Holding only Right runs into the first lethal pit or hazard, unless a wall stops it first:
    // take the first click-fixture level (d4 or d5, where pits are lethal) where it dies, and the
    // tick of that death.
    let mut found = None;
    'levels: for (d, salt) in [4, 5].into_iter().flat_map(|d| (0..16).map(move |salt| (d, salt))) {
        let f = fx_salt(d, salt);
        let start = f.l().start_tick;
        let mut probe = f.session();
        probe.input_at([start, 0, RIGHT]);
        for t in start + 1..start + 60 * 240 {
            probe.catch_up(t);
            if probe.waiting_for_respawn() {
                found = Some((f, t));
                break 'levels;
            }
        }
    }
    let (f, d) = found.expect("running without jumping dies on some level");
    let l = f.l();
    let start = l.start_tick;
    // Same run, but Right is let go 5 ticks after the death, before the next frame.
    let mut s = f.session();
    s.input_at([start, 0, RIGHT]);
    assert!(!s.input_at([d + 5, 0, 0]), "queued, not a rollback");
    let a = s.catch_up(d + 60);
    assert!(a.died.is_some() && s.waiting_for_respawn());
    assert_eq!(s.player().buttons & RIGHT, 0, "Right stays let go for the next attempt");
    // After the count-in the player stands still, and the replay reproduces the run.
    s.respawned();
    let from = s.player().clone();
    let t = s.tick();
    s.catch_up(t + 240);
    assert_eq!(s.player().body.vx, 0);
    assert!(s.player().body.x <= from.body.x + 1, "no walking without Right");
    let r = mpe_score::score_replay(&f.level, &f.beats, &f.p, &s.replay()).unwrap();
    assert_eq!(r["deaths"], s.report()["deaths"]);
}

/// The beat cue's grid follows the section a press is judged in: standing still on the last
/// platform of a section while the music moves into the next, the judging section stays the
/// platform's (12 sec 3 and 6, SPEC-NOTES 57ag).
#[test]
fn the_judging_section_is_the_platform_stood_on() {
    let f = fx(4);
    let l = f.l();
    let a = (0..l.actions.len() - 1)
        .find(|&i| l.actions[i].judged && l.actions[i + 1].section != l.actions[i].section)
        .expect("an action ends its section");
    let golden = l.golden_events(&f.song());
    let mut s = f.session();
    assert_eq!(s.judging_section(), s.player().standing_on().map(|i| l.actions[i].section));
    // Play the golden path until the player stands on action a's platform, then let go.
    let mut t = l.start_tick;
    let mut next = 0;
    while s.player().standing_on() != Some(a) || !s.player().body.grounded {
        while next < golden.len() && golden[next][0] <= t {
            s.input_at(golden[next]);
            next += 1;
        }
        t += 1;
        s.catch_up(t);
        assert!(t < l.actions[a].tick + 240, "the golden path reaches action {a}'s platform");
    }
    assert_eq!(s.judging_section(), Some(l.actions[a].section));
    s.input_at([t + 1, 0, 0]);
    s.catch_up(l.actions[a + 1].tick + 240);
    assert_eq!(s.player().standing_on(), Some(a), "still on the platform");
    assert_eq!(s.judging_section(), Some(l.actions[a].section));
    assert_ne!(s.judging_section(), Some(l.actions[a + 1].section), "the music has moved on");
}
