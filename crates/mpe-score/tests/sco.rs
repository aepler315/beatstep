//! SCO-01..10 (spec 15).

use mpe_core::content_id;
use mpe_gen::plan::Song;
use mpe_physics::PhysicsProfile;
use mpe_score::calib::{clicks, tap_offset, TapResult};
use mpe_score::level::MAX_LEVEL_TICK;
use mpe_score::replay::{events_from_bytes, events_to_bytes};
use mpe_score::score::{grade_for, Grade};
use mpe_score::{
    play, score, score_replay, score_with_loop, Assists, Level, LoopMap, Replay, Run, RunEvent, ATTEMPT, JUMP, RIGHT,
};
use serde_json::{json, Value};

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
    fn report(&self, events: Vec<[i64; 3]>, assists: Assists) -> Value {
        let l = self.l();
        let mut r = Replay::new(&l.level_key, l.start_tick, events);
        r.assists = assists;
        score_replay(&self.level, &self.beats, &self.p, &r).unwrap()
    }
}

#[test]
fn sco01_grade_boundaries() {
    for sign in [1, -1] {
        for (e, g) in [
            (35_000, Grade::Perfect),
            (35_001, Grade::Great),
            (70_000, Grade::Great),
            (70_001, Grade::Good),
            (120_000, Grade::Good),
            (120_001, Grade::Off),
        ] {
            assert_eq!(grade_for(sign * e, false), g, "{}", sign * e);
        }
    }
    assert_eq!(grade_for(52_500, true), Grade::Perfect);
    assert_eq!(grade_for(52_501, true), Grade::Great);
}

#[test]
fn sco07_golden_replay_all_perfect_grade_s() {
    let f = fx(3);
    let golden = f.l().golden_events(&f.song());
    let r = f.report(golden, Assists::default());
    assert_eq!(r["cleared"], true, "{r}");
    assert_eq!(r["grade"], "S", "{}", r["counts"]);
    assert_eq!(r["counts"]["missed"], 0);
    let judged = r["judgments"].as_array().unwrap();
    assert!(!judged.is_empty());
    assert!(judged.iter().all(|j| j["grade"] == "perfect"), "{}", r["counts"]);
    assert!(judged.iter().all(|j| j["error_us"].as_i64().unwrap().abs() <= 1), "golden presses sit on the grid");
    assert_eq!(r["pace_permille"], 1000);
    assert_eq!(r["deaths"], 0);
}

#[test]
fn sco02_one_beat_late_on_the_next_beat_is_perfect() {
    // Follow the golden path, but stop for exactly one beat just before a flat jump, then go
    // on with every later event one beat late. That jump is pressed a beat after its golden
    // beat, on the next beat, at about the same place: perfect, though out of its own window.
    // Most click-fixture levels have gaps or rises where a flat jump used to be, so take the
    // first level (d3 first, then d4 and d5) that has a flat jump with a run-up.
    let (f, flat) = [3u8, 4, 5]
        .into_iter()
        .flat_map(|d| (0..16).map(move |salt| (d, salt)))
        .find_map(|(d, salt)| {
            let f = if salt == 0 { fx(d) } else { fx_salt(d, salt) };
            let l = f.l();
            let i = (1..l.actions.len()).find(|&i| {
                let a = &l.actions[i];
                a.judged && f.level["actions"][i]["verb"] == "flat" && a.tick - l.actions[i - 1].land_tick >= 80
            })?;
            Some((f, i))
        })
        .expect("a flat jump with a run-up");
    let l = f.l();
    let song = f.song();
    let a = l.actions[flat].clone();
    let beat = 120; // ticks per beat at 120 BPM
    let stop = a.tick - 40;
    let mut ev: Vec<[i64; 3]> = l.golden_events(&song).into_iter().filter(|e| e[0] < stop).collect();
    ev.push([stop, 0, 0]);
    ev.push([stop + beat, 0, RIGHT]);
    ev.extend(l.golden_events(&song).into_iter().filter(|e| e[0] >= stop).map(|e| [e[0] + beat, e[1], e[2]]));
    let golden = l.golden_trace(&f.p);
    let run = play(
        &l,
        &f.p,
        &song,
        &ev,
        Some((a.land_tick + beat - l.start_tick + 60) as u64),
        Assists::default(),
        &golden,
        false,
    );
    let r = score(&l, &song, &run, Assists::default());
    let j = r["judgments"].as_array().unwrap().iter().find(|j| j["action"] == flat).unwrap().clone();
    assert_eq!(j["grade"], "perfect", "{j}");
    assert!(r["pace_permille"].as_i64().unwrap() < 1000);
}

#[test]
fn sco03_attribution_after_stopping_and_after_a_respawn() {
    let f = fx(3);
    let l = f.l();
    let song = f.song();
    let golden = l.golden_trace(&f.p);
    let g = l.golden_events(&song);
    // Stop for two beats before the first judged action, then go on: the press still belongs
    // to that action (attribution by place).
    let first = l.actions.iter().position(|a| a.judged).unwrap();
    let a0 = &l.actions[first];
    let stop_at = a0.tick - 60;
    let mut ev: Vec<[i64; 3]> = vec![[l.start_tick, 0, RIGHT], [stop_at, 0, 0], [stop_at + 240, 0, RIGHT]];
    let late = 240;
    for e in g.iter().skip(1) {
        ev.push([e[0] + late, e[1], e[2]]);
    }
    let run = play(&l, &f.p, &song, &ev, None, Assists::default(), &golden, false);
    let firsts: Vec<usize> = run
        .events
        .iter()
        .filter_map(|e| if let RunEvent::Takeoff { action, .. } = e { Some(*action) } else { None })
        .take(5)
        .collect();
    assert_eq!(firsts[0], first, "{:?}", &run.events[..5.min(run.events.len())]);
    // Die: follow the golden path but skip one gap jump, respawn, then play the golden path
    // from the checkpoint. Presses after the respawn go to the actions after the checkpoint.
    let gaps: Vec<usize> = (0..l.actions.len()).filter(|&i| f.level["actions"][i]["verb"] == "gap" && i > 20).collect();
    let mut found = None;
    for &gi in &gaps {
        let t = l.actions[gi].tick;
        let ev: Vec<[i64; 3]> = g.iter().copied().filter(|e| e[0] < t).chain([[t, 0, RIGHT]]).collect();
        let probe =
            play(&l, &f.p, &song, &ev, Some((t - l.start_tick + 2400) as u64), Assists::default(), &golden, false);
        if let Some(RunEvent::Respawn { tick, checkpoint_tick }) =
            probe.events.iter().find(|e| matches!(e, RunEvent::Respawn { .. })).cloned()
        {
            found = Some((ev, tick, checkpoint_tick));
            break;
        }
    }
    let (mut ev, died, checkpoint_tick) = found.expect("skipping a gap jump kills");
    // The count-in starts a bar before the checkpoint; mark the new attempt there.
    let cps: Vec<&mpe_score::level::Checkpoint> = l.checkpoints.iter().filter(|c| c.tick == checkpoint_tick).collect();
    let count_in = if cps.is_empty() { l.start_tick } else { checkpoint_tick - 480 };
    ev.push([count_in.max(0), 0, RIGHT | ATTEMPT]);
    for e in g.iter().skip(1).filter(|e| e[0] >= checkpoint_tick) {
        ev.push(*e);
    }
    let run = play(&l, &f.p, &song, &ev, None, Assists::default(), &golden, false);
    assert_eq!(run.deaths, 1, "died at {died}");
    assert!(run.cleared, "the golden path after the respawn reaches the goal");
    let r = score(&l, &song, &run, Assists::default());
    for j in r["judgments"].as_array().unwrap() {
        let a = &l.actions[j["action"].as_u64().unwrap() as usize];
        if a.tick >= checkpoint_tick {
            assert_eq!(j["grade"], "perfect", "{j}");
        }
    }
    assert_eq!(r["deaths"], 1);
    assert_ne!(r["grade"], "S");
}

#[test]
fn sco04_scores_are_deterministic() {
    // Same replay, same report, every time; the cross-target part is the determinism check.
    let f = fx(3);
    let g = f.l().golden_events(&f.song());
    let s = mpe_score::selftest::scripted_events(&g);
    let a = content_id(&f.report(s.clone(), Assists::default())).unwrap();
    let b = content_id(&f.report(s, Assists::default())).unwrap();
    assert_eq!(a, b);
}

#[test]
fn sco05_combo_and_pace_by_hand() {
    // A scripted replay, scored again by hand from its judgments with the 12 sec 4 formulas.
    let f = fx(3);
    let l = f.l();
    let g = l.golden_events(&f.song());
    let r = f.report(mpe_score::selftest::scripted_events(&g), Assists::default());
    let js = r["judgments"].as_array().unwrap();
    let pts = |g: &str| match g {
        "perfect" => 300,
        "great" => 200,
        "good" => 100,
        "off" => 25,
        _ => 0,
    };
    let (mut score, mut combo, mut sum) = (0i64, 0i64, 0i64);
    for j in js {
        let p = pts(j["grade"].as_str().unwrap());
        let mult = 1000 + 25 * combo.min(40);
        score += (p * mult + 500) / 1000;
        sum += p;
        combo = if p >= 100 { combo + 1 } else { 0 };
    }
    let pace = r["pace_permille"].as_i64().unwrap();
    let bonus = (sum * pace + 5000) / 10_000;
    assert_eq!(r["score"].as_i64().unwrap(), score + bonus, "{}", r["counts"]);
    let acc = (1000 * sum + 150 * js.len() as i64) / (300 * js.len() as i64);
    assert_eq!(r["accuracy_permille"].as_i64().unwrap(), acc);
    // The scripted shifts give a mix of grades.
    let c = &r["counts"];
    assert!(
        c["perfect"].as_i64().unwrap() > 0 && c["great"].as_i64().unwrap() > 0 && c["off"].as_i64().unwrap() > 0,
        "{c}"
    );
}

#[test]
fn sco06_drops_and_free_play_not_judged() {
    let f = fx(3);
    let mut level = f.level.clone();
    // Mark section 1 free play and turn one action into a drop.
    for z in level["zones"].as_array_mut().unwrap() {
        if z["section"] == 1 {
            z["free_play"] = true.into();
        }
    }
    let drop_i = 3;
    level["actions"][drop_i]["kind"] = "drop".into();
    let l = Level::from_json(&level).unwrap();
    assert!(!l.actions[drop_i].judged);
    let free: Vec<usize> = (0..l.actions.len()).filter(|&i| l.actions[i].section == 1).collect();
    assert!(!free.is_empty() && free.iter().all(|&i| !l.actions[i].judged));
    let song = f.song();
    let golden = l.golden_trace(&f.p);
    let run = play(&l, &f.p, &song, &l.golden_events(&song), None, Assists::default(), &golden, false);
    let r = score(&l, &song, &run, Assists::default());
    for j in r["judgments"].as_array().unwrap() {
        let i = j["action"].as_u64().unwrap() as usize;
        assert!(i != drop_i && !free.contains(&i));
    }
}

/// 12 sec 3: a section whose last zone is a free region keeps its other actions judged.
#[test]
fn sco06b_free_zone_at_a_section_end_leaves_the_rest_judged() {
    let f = fx(3);
    let mut level = f.level.clone();
    let zones = level["zones"].as_array_mut().unwrap();
    let k = zones.iter().position(|z| z["section"] == 1).unwrap();
    let tx1 = zones[k]["tx1"].as_i64().unwrap();
    zones[k]["tx1"] = (tx1 - 1).into();
    let mut free = zones[k].clone();
    free["tx0"] = (tx1 - 1).into();
    free["tx1"] = tx1.into();
    free["free_play"] = true.into();
    zones.insert(k + 1, free);
    let l = Level::from_json(&level).unwrap();
    let judged: Vec<usize> = (0..l.actions.len())
        .filter(|&i| l.actions[i].section == 1 && l.actions[i].jump && level["actions"][i].get("subdivision").is_some())
        .collect();
    assert!(!judged.is_empty());
    assert!(judged.iter().all(|&i| l.actions[i].judged), "section 1's judged jumps stay judged");
    assert!(!l.section_free[1]);
}

/// Imported levels: a grid past the cell budget, a size that does not fit 32 bits and a zone
/// naming a huge section are refused before anything is allocated for them (SPEC-NOTES 57g).
#[test]
fn sco06c_oversized_imported_levels_are_refused() {
    let f = fx(3);
    // 1 000 000 × 2 001 empty cells in a few kilobytes of RLE (one run per row).
    let mut raw = Vec::new();
    for _ in 0..2001 {
        raw.extend_from_slice(&[0x00, 0xc0, 0x84, 0x3d]);
    }
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let rle: String = raw
        .chunks(3)
        .flat_map(|c| {
            let n = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
            [18, 12, 6, 0].map(|sh| A[(n >> sh & 63) as usize] as char)
        })
        .collect();
    let mut level = f.level.clone();
    level["grid"] = serde_json::json!({"width": 1_000_000, "height": 2001, "origin_ty": 0, "rle": rle});
    let e = Level::from_json(&level).err().unwrap();
    assert!(e.contains("cells"), "{e}");
    let mut level = f.level.clone();
    level["grid"]["width"] = ((1u64 << 32) + 1).into();
    assert!(Level::from_json(&level).err().unwrap().contains("out of range"));
    let mut level = f.level.clone();
    level["zones"][0]["section"] = (1u64 << 40).into();
    assert!(Level::from_json(&level).err().unwrap().contains("past the number of zones"));
    // u64::MAX used to overflow `max + 1` before the zone count check.
    let mut level = f.level.clone();
    level["zones"][0]["section"] = u64::MAX.into();
    assert!(Level::from_json(&level).err().unwrap().contains("past the number of zones"));
    let mut level = f.level.clone();
    level["actions"][0]["section"] = (-1i64).into();
    assert!(Level::from_json(&level).err().unwrap().contains("out of range"));
    // a subdivision is a loop count in the grid search: 10^9 would hang scoring
    let i = f.level["actions"].as_array().unwrap().iter().position(|a| a.get("subdivision").is_some()).unwrap();
    for bad in [serde_json::json!(1_000_000_000), serde_json::json!(0), serde_json::json!(5), serde_json::json!("2")] {
        let mut level = f.level.clone();
        level["actions"][i]["subdivision"] = bad.clone();
        assert!(Level::from_json(&level).err().unwrap().contains("subdivision"), "{bad}");
    }
    // A land_tick near i64::MAX overflowed `land_tick + tail` in golden_trace, which both
    // Game::new and score_replay build; a merely huge one made the trace effectively unbounded.
    let last = f.level["actions"].as_array().unwrap().len() - 1;
    for (field, bad) in [
        ("land_tick", i64::MAX),
        ("land_tick", MAX_LEVEL_TICK + 1),
        ("tick", i64::MIN),
        ("hold_ticks", i64::MAX),
        ("hold_ticks", -1),
        ("window_early_ticks", i64::MAX),
        ("window_late_ticks", i64::MAX),
    ] {
        let mut level = f.level.clone();
        level["actions"][last][field] = bad.into();
        let e = Level::from_json(&level).err().unwrap_or_else(|| panic!("{field} {bad} was accepted"));
        assert!(e.contains("out of range"), "{field} {bad}: {e}");
    }
    let mut level = f.level.clone();
    level["start_tick"] = i64::MAX.into();
    assert!(Level::from_json(&level).err().unwrap().contains("start_tick"));
    if f.level["checkpoints"].as_array().is_some_and(|c| !c.is_empty()) {
        let mut level = f.level.clone();
        level["checkpoints"][0]["sample"] = i64::MAX.into();
        assert!(Level::from_json(&level).err().unwrap().contains("checkpoint sample"));
    }
    // Tile coordinates are multiplied into physics units: 2^47 overflowed `goal.tx * U` in
    // `at_goal`, which the golden trace checks before its first step (SPEC-NOTES 57n).
    let mut bad =
        vec![("/goal/tx", 1i64 << 47), ("/goal/ty", i64::MIN), ("/spawn/x", i64::MAX), ("/spawn/y", -(1i64 << 62))];
    if f.level["checkpoints"].as_array().is_some_and(|c| !c.is_empty()) {
        bad.push(("/checkpoints/0/tx", 1i64 << 47));
        bad.push(("/checkpoints/0/ty", i64::MAX));
    }
    for (path, n) in bad {
        let mut level = f.level.clone();
        *level.pointer_mut(path).unwrap() = n.into();
        let e = Level::from_json(&level).err().unwrap_or_else(|| panic!("{path} {n} was accepted"));
        assert!(e.contains("out of range"), "{path} {n}: {e}");
    }
    let mut level = f.level.clone();
    level["goal"]["tx"] = mpe_score::level::MAX_LEVEL_TILE.into();
    assert!(Level::from_json(&level).is_ok());
    assert!(Level::from_json(&f.level).is_ok());
}

#[test]
fn sco08_tap_test() {
    let c = clicks(1_000_000);
    // +40 ms with ±10 ms jitter, a wild first tap (discarded) and two outliers.
    let jitter = [
        3_000i64, -7_000, 9_000, -2_000, 10_000, -10_000, 1_000, -4_000, 6_000, -9_000, 0, 5_000, -6_000, 8_000,
        -1_000, 2_000,
    ];
    let mut taps: Vec<i64> = c.iter().zip(jitter).map(|(&c, j)| c + 40_000 + j).collect();
    taps[0] += 250_000;
    taps[6] += 230_000; // outlier
    taps[11] -= 200_000; // outlier
    match tap_offset(&taps, &c) {
        TapResult::Offset { offset_us, used } => {
            assert!((offset_us - 40_000).abs() <= 5_000, "{offset_us}");
            assert_eq!(used, 10);
        }
        r => panic!("{r:?}"),
    }
    // Too few taps.
    assert!(matches!(tap_offset(&taps[..10], &c), TapResult::TryAgain { .. }));
}

#[test]
fn sco09_assists_flagged_level_unchanged() {
    let f = fx(3);
    let key = f.level["level_key"].clone();
    let l = f.l();
    let song = f.song();
    // Auto-jump with the player only holding right reaches the goal with all perfects.
    let a = Assists { auto_jump: true, ..Default::default() };
    let r = f.report(vec![[l.start_tick, 0, RIGHT]], a);
    assert_eq!(r["assist"], true);
    assert_eq!(r["cleared"], true);
    assert_eq!(r["counts"]["missed"], 0, "{}", r["counts"]);
    for a in [
        Assists { wide_windows: true, ..Default::default() },
        Assists { beat_cue: true, ..Default::default() },
        Assists { speed_permille: 750, ..Default::default() },
    ] {
        let r = f.report(l.golden_events(&song), a);
        assert_eq!(r["assist"], true);
        assert_eq!(r["level_key"], key);
    }
    assert_eq!(f.report(l.golden_events(&song), Assists::default())["assist"], false);
    // Wider windows turn a 50 ms error into a perfect.
    assert_eq!(grade_for(50_000, true), Grade::Perfect);
}

#[test]
fn sco10_replay_size_and_round_trip() {
    let mut ev = Vec::new();
    let mut t = 0i64;
    for i in 0..600i64 {
        t += 60 + (i * 37) % 200;
        ev.push([t, (i * 997) % 4167, if i % 2 == 0 { RIGHT | JUMP } else { RIGHT }]);
    }
    let b = events_to_bytes(&ev);
    assert!(b.len() < 5 * 1024, "{} bytes", b.len());
    assert_eq!(events_from_bytes(&b).unwrap(), ev);
    // JSON round trip, and a respawn's backward tick survives the zigzag delta.
    let mut r = Replay::new("sha256:00", 0, ev.clone());
    r.events.push([100, 0, RIGHT | ATTEMPT]);
    r.play_ticks = Some(123_456);
    let back = Replay::from_json(&r.to_json()).unwrap();
    assert_eq!(back, r);
    assert_eq!(events_from_bytes(&events_to_bytes(&r.events)).unwrap(), r.events);
    // A replay may not ask to be played for longer than the four-hour budget: with no events
    // the player stands at spawn and the run would play every tick it names (SPEC-NOTES 57m).
    for n in [json!(mpe_score::play::MAX_PLAY_TICKS + 1), json!(u64::MAX), json!(-1), json!(1.5), json!("9")] {
        let mut v = r.to_json();
        v["play_ticks"] = n.clone();
        assert!(Replay::from_json(&v).is_err(), "play_ticks {n} was accepted");
    }
    let mut v = r.to_json();
    v["play_ticks"] = json!(mpe_score::play::MAX_PLAY_TICKS);
    assert_eq!(Replay::from_json(&v).unwrap().play_ticks, Some(mpe_score::play::MAX_PLAY_TICKS));
    v["play_ticks"] = Value::Null;
    assert_eq!(Replay::from_json(&v).unwrap().play_ticks, None);
    // An event tick past any reachable tick is rejected before it can overflow µs arithmetic:
    // an attempt marker after a death is applied whatever its tick (SPEC-NOTES 57ab).
    use mpe_score::replay::MAX_EVENT_TICK;
    for tick in [9_007_199_254_740_991, MAX_EVENT_TICK + 1, i64::MAX] {
        let mut bad = r.clone();
        bad.events.push([tick, 0, RIGHT | JUMP | ATTEMPT]);
        assert!(Replay::from_json(&bad.to_json()).is_err(), "tick {tick} was accepted");
        assert!(events_from_bytes(&events_to_bytes(&bad.events)).is_err(), "tick {tick} was decoded");
    }
    let mut edge = r.clone();
    edge.events.push([MAX_EVENT_TICK, 0, RIGHT | JUMP | ATTEMPT]);
    assert_eq!(Replay::from_json(&edge.to_json()).unwrap(), edge);
    assert_eq!(mpe_score::tick_us(MAX_EVENT_TICK) / 1_000_000 / 3600, 7, "about seven hours");
    // Garbage is rejected, never a panic.
    assert!(events_from_bytes(&[0xff; 12]).is_err());
    assert!(events_from_bytes(&[5, 1]).is_err());
}

/// The fixture song's audio runs 96.5 s (2 127 825 frames at 22 050 Hz); its last beat is at
/// 95.5 s. The shell loops the last phrase from 88 s (13 sec 5).
fn fixture_loop() -> LoopMap {
    LoopMap::new(88_000_000, 96_500_000).unwrap()
}

/// The report for one take-off of judged action `i` pressed at song time `press_us`.
fn one_press(f: &Fx, i: usize, press_us: i64, lp: Option<&LoopMap>) -> Value {
    let l = f.l();
    let (press_tick, _) = mpe_score::tick_sub(press_us);
    let run = Run {
        events: vec![RunEvent::Takeoff { action: i, press_tick, press_us }],
        deaths: 0,
        cleared: true,
        tick: press_tick + 1,
        play_ticks: 1,
        trace: Vec::new(),
    };
    let r = score_with_loop(&l, &f.song(), &run, Assists::default(), lp);
    r["judgments"].as_array().unwrap().iter().find(|j| j["action"] == i).unwrap().clone()
}

#[test]
fn sco_presses_during_the_end_loop_are_judged_against_the_looped_beats() {
    let f = fx(3);
    let l = f.l();
    let lp = fixture_loop();
    let i = l.actions.iter().position(|a| a.judged).unwrap();
    // Exactly on a looped beat: on time. The loop's beat at 89.5 s is heard at 98 s, 106.5 s, …;
    // its first beat (88 s) at each seam, 96.5 s and 105 s.
    for t in [96_500_000, 98_000_000, 105_000_000, 106_500_000, 96_500_000 + 9 * lp.len_us()] {
        let j = one_press(&f, i, t, Some(&lp));
        assert_eq!((j["grade"].as_str(), j["error_us"].as_i64()), (Some("perfect"), Some(0)), "{t}: {j}");
        // Without the loop the grid stops at the last beat: off, as before.
        assert_eq!(one_press(&f, i, t, None)["grade"], "off", "{t}");
    }
    // Either side of a seam: 40 ms before the head heard at 105 s, 20 ms after the seam at 96.5 s.
    assert_eq!(one_press(&f, i, 104_960_000, Some(&lp))["error_us"], -40_000);
    assert_eq!(one_press(&f, i, 96_520_000, Some(&lp))["error_us"], 20_000);
    // Just before the audio's end the loop's first beat, heard at the end, is the nearest.
    assert_eq!(one_press(&f, i, 96_480_000, Some(&lp))["error_us"], -20_000);
    // Earlier presses are judged against the song's own grid, loop or not.
    for t in [2_010_000, 50_000_000, 87_990_000, 95_490_000] {
        assert_eq!(one_press(&f, i, t, Some(&lp)), one_press(&f, i, t, None), "{t}");
    }
}

#[test]
fn sco_replay_loop_field_round_trips_and_is_optional() {
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_events(&f.song());
    let mut r = Replay::new(&l.level_key, l.start_tick, golden.clone());
    r.looped = Some(fixture_loop());
    let v = r.to_json();
    assert_eq!(v["loop"], serde_json::json!({"loop_start_us": 88_000_000, "end_us": 96_500_000}));
    assert_eq!(Replay::from_json(&v).unwrap(), r);
    // An old replay without the field loads with no loop.
    let mut old = v.clone();
    old.as_object_mut().unwrap().remove("loop");
    assert_eq!(Replay::from_json(&old).unwrap().looped, None);
    // A loop that cannot be rebuilt is an error, never a silent change of judging.
    for bad in [
        serde_json::json!({"loop_start_us": 5}),
        serde_json::json!({"loop_start_us": 10, "end_us": 5}),
        serde_json::json!({"loop_start_us": 0, "end_us": 100_000}),
        serde_json::json!({"loop_start_us": -1, "end_us": 9_000_000}),
        serde_json::json!({"loop_start_us": 0, "end_us": i64::MAX}),
    ] {
        let mut b = v.clone();
        b["loop"] = bad.clone();
        assert!(Replay::from_json(&b).is_err(), "{bad}");
    }
    // The golden path ends before the loop: the same report with the loop as without it.
    assert_eq!(
        score_replay(&f.level, &f.beats, &f.p, &r).unwrap(),
        f.report(golden, Assists::default()),
        "pre-loop judging unchanged"
    );
}

/// A judged action's `beat_index` is kept at full width and reported as given, so a level with
/// 2^32 + 1 scores the same on wasm32 as natively instead of reporting beat 1 there
/// (SPEC-NOTES 57ae).
#[test]
fn beat_indexes_past_u32_are_reported_as_given() {
    let f = fx(3);
    let mut level = f.level.clone();
    let l0 = Level::from_json(&level).unwrap();
    let i = (0..l0.actions.len()).find(|&i| l0.actions[i].judged).unwrap();
    level["actions"][i]["beat_index"] = json!(4_294_967_297u64);
    let l = Level::from_json(&level).unwrap();
    assert_eq!(l.actions[i].beat, 4_294_967_297);
    let song = f.song();
    let golden = l.golden_trace(&f.p);
    let run = play(&l, &f.p, &song, &l.golden_events(&song), None, Assists::default(), &golden, false);
    let r = score(&l, &song, &run, Assists::default());
    let j = r["judgments"].as_array().unwrap().iter().find(|j| j["action"] == i).unwrap();
    assert_eq!(j["beat_index"].as_u64(), Some(4_294_967_297), "{j}");
}

/// A tick that carries the body past the goal and into a hazard is a death, as in the
/// generator's verifier: the clear is not awarded and the run respawns (13 sec 4, SPEC-NOTES 57af).
#[test]
fn dying_on_the_tick_that_reaches_the_goal_is_a_death() {
    use mpe_core::grid::{EMPTY, HAZARD};
    use mpe_physics::sim::col;
    let f = fx(3);
    let l = f.l();
    let golden = l.golden_trace(&f.p);
    let k = golden.iter().position(|b| l.at_goal(b, &f.p)).expect("the golden path reaches the goal");
    let row = col(golden[k].y);
    assert!(!l.at_goal(&golden[k - 1], &f.p));
    let mut grid = l.grid.clone();
    assert_eq!(grid.get(l.goal.0, row), EMPTY);
    grid.set(l.goal.0, row, HAZARD);
    let mut level = f.level.clone();
    level["grid"]["rle"] = Value::from(grid.encode_rle());
    let l2 = Level::from_json(&level).unwrap();
    let song = f.song();
    let run = play(&l2, &f.p, &song, &l2.golden_events(&song), Some(k as u64 + 10), Assists::default(), &golden, false);
    assert!(run.deaths >= 1, "the lethal step is a death");
    let first = run.events.iter().find_map(|e| match e {
        RunEvent::Respawn { tick, .. } => Some(*tick),
        _ => None,
    });
    assert_eq!(first, Some(l.start_tick + k as i64), "{:?}", run.events.last());
}

/// Each jump action owns the platform its golden jump actually takes off from, also when the
/// golden press is buffered before the previous jump lands: the body at the press tick is still
/// in the air, so ownership looks for the grounded tick the jump leaves from. The golden run then
/// attributes one takeoff to every jump action, in order (12 sec 2, SPEC-NOTES 57ai).
#[test]
fn a_buffered_golden_press_owns_the_platform_it_takes_off_from() {
    let takeoffs = |run: &Run| -> Vec<usize> {
        run.events
            .iter()
            .filter_map(|e| match e {
                RunEvent::Takeoff { action, .. } => Some(*action),
                _ => None,
            })
            .collect()
    };
    let mut checked = 0;
    for d in 1..=3u8 {
        let f = fx(d);
        let l0 = f.l();
        let jumps: Vec<usize> = (0..l0.actions.len()).filter(|&i| l0.actions[i].jump).collect();
        for w in jumps.windows(2) {
            let (prev, i) = (w[0], w[1]);
            // Press a few ticks before the previous jump lands, inside the jump buffer.
            let press = l0.actions[prev].land_tick - 4;
            if press <= l0.actions[prev].tick + l0.actions[prev].hold {
                continue;
            }
            let mut level = f.level.clone();
            let shift = l0.actions[i].tick - press;
            level["actions"][i]["tick"] = json!(press);
            level["actions"][i]["land_tick"] = json!(l0.actions[i].land_tick - shift);
            let Ok(l) = Level::from_json(&level) else { continue };
            let golden = l.golden_trace(&f.p);
            if golden.get((press - l.start_tick) as usize).is_none_or(|b| b.grounded) {
                continue;
            }
            let song = f.song();
            let run = play(&l, &f.p, &song, &l.golden_events(&song), None, Assists::default(), &golden, false);
            if !run.cleared || run.deaths > 0 {
                continue; // the earlier jump no longer fits this level's terrain
            }
            assert_eq!(takeoffs(&run), jumps, "d{d}: action {i} pressed at {press}, buffered");
            checked += 1;
        }
    }
    assert!(checked > 0, "some buffered press still clears its level");
}

/// An action naming a section past the level's sections is refused at full width, so 2^32 + 1
/// is an error natively as on wasm32 instead of being scored with defaults (SPEC-NOTES 57am).
#[test]
fn action_sections_past_the_sections_are_refused_on_every_target() {
    let f = fx(3);
    let n = f.level["zones"].as_array().unwrap().iter().filter_map(|z| z["section"].as_u64()).max().unwrap() + 1;
    for bad in [json!(n), json!(4_294_967_297u64), json!(-1)] {
        let mut level = f.level.clone();
        level["actions"][0]["section"] = bad.clone();
        let e = Level::from_json(&level).err().unwrap_or_else(|| panic!("section {bad} was accepted"));
        assert!(e.contains("out of range"), "{bad}: {e}");
    }
    let mut level = f.level.clone();
    level["actions"][0]["section"] = json!(n - 1);
    assert!(Level::from_json(&level).is_ok());
}
