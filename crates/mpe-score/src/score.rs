//! Judging and the score (12 sec 3–4). All integer arithmetic.

use crate::level::Level;
use crate::loopmap::LoopMap;
use crate::play::{Assists, Run, RunEvent};
use mpe_core::decimal::round_div64;
use mpe_gen::plan::Song;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Perfect,
    Great,
    Good,
    Off,
    Missed,
}

impl Grade {
    pub fn name(self) -> &'static str {
        match self {
            Grade::Perfect => "perfect",
            Grade::Great => "great",
            Grade::Good => "good",
            Grade::Off => "off",
            Grade::Missed => "missed",
        }
    }
    pub fn points(self) -> i64 {
        match self {
            Grade::Perfect => 300,
            Grade::Great => 200,
            Grade::Good => 100,
            Grade::Off => 25,
            Grade::Missed => 0,
        }
    }
    fn combo(self) -> bool {
        matches!(self, Grade::Perfect | Grade::Great | Grade::Good)
    }
}

/// Grade for a timing error (12 sec 3); wider judgment multiplies every window by 1.5.
pub fn grade_for(error_us: i64, wide: bool) -> Grade {
    let e = error_us.abs();
    let w = |ms: i64| if wide { ms * 1500 } else { ms * 1000 };
    if e <= w(35) {
        Grade::Perfect
    } else if e <= w(70) {
        Grade::Great
    } else if e <= w(120) {
        Grade::Good
    } else {
        Grade::Off
    }
}

#[derive(Debug, Clone, Copy)]
struct Judgment {
    grade: Grade,
    error_us: i64,
    paced: bool,
}

/// The `ScoreReport` (`mpe.score/1`) for a played run, with no end-of-song loop.
pub fn score(level: &Level, song: &Song, run: &Run, assists: Assists) -> Value {
    score_with_loop(level, song, run, assists, None)
}

/// The `ScoreReport` for a played run whose audio loops past its end as `lp` says: presses made
/// while the loop plays are judged against the beats as they are heard (13 sec 5).
pub fn score_with_loop(level: &Level, song: &Song, run: &Run, assists: Assists, lp: Option<&LoopMap>) -> Value {
    let n = level.actions.len();
    let mut j: Vec<Option<Judgment>> = vec![None; n];
    for e in &run.events {
        match *e {
            RunEvent::Takeoff { action, press_tick, press_us } => {
                let a = &level.actions[action];
                if !a.judged || j[action].is_some() {
                    continue;
                }
                let g = level.nearest_heard_grid_us(song, a.section, press_us, lp).unwrap_or(press_us);
                let err = press_us - g;
                let paced = press_tick >= a.tick - a.early && press_tick <= a.tick + a.late;
                j[action] = Some(Judgment { grade: grade_for(err, assists.wide_windows), error_us: err, paced });
            }
            RunEvent::Left { action } => {
                if level.actions[action].judged && j[action].is_none() {
                    j[action] = Some(Judgment { grade: Grade::Missed, error_us: 0, paced: false });
                }
            }
            RunEvent::Respawn { checkpoint_tick, .. } => {
                // Judgments after the checkpoint are cleared and re-earned (12 sec 4).
                for (i, a) in level.actions.iter().enumerate() {
                    if a.tick >= checkpoint_tick {
                        j[i] = None;
                    }
                }
            }
        }
    }
    let mut judgments = Vec::new();
    let mut counts = [0i64; 5];
    let (mut score, mut combo, mut max_combo, mut sum_points, mut judged, mut paced) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
    for (i, a) in level.actions.iter().enumerate() {
        if !a.judged {
            continue;
        }
        let jj = j[i].unwrap_or(Judgment { grade: Grade::Missed, error_us: 0, paced: false });
        judged += 1;
        let pts = jj.grade.points();
        sum_points += pts;
        paced += jj.paced as i64;
        let mult = 1000 + 25 * combo.min(40);
        score += round_div64(pts * mult, 1000);
        combo = if jj.grade.combo() { combo + 1 } else { 0 };
        max_combo = max_combo.max(combo);
        counts[jj.grade as usize] += 1;
        judgments.push(json!({"action": i, "beat_index": a.beat, "grade": jj.grade.name(), "error_us": jj.error_us}));
    }
    let pace_permille = if judged > 0 { round_div64(1000 * paced, judged) } else { 1000 };
    let pace_bonus = round_div64(sum_points * pace_permille, 10_000);
    let accuracy_permille = if judged > 0 { round_div64(1000 * sum_points, 300 * judged) } else { 1000 };
    let missed = counts[Grade::Missed as usize];
    let grade = if accuracy_permille >= 950 && missed == 0 && run.deaths == 0 {
        "S"
    } else if accuracy_permille >= 900 {
        "A"
    } else if accuracy_permille >= 800 {
        "B"
    } else if accuracy_permille >= 650 {
        "C"
    } else {
        "D"
    };
    json!({
        "schema": "mpe.score/1",
        "level_key": level.level_key,
        "judgments": judgments,
        "counts": {"perfect": counts[0], "great": counts[1], "good": counts[2], "off": counts[3], "missed": counts[4]},
        "score": score + pace_bonus,
        "max_combo": max_combo,
        "pace_permille": pace_permille,
        "accuracy_permille": accuracy_permille,
        "grade": grade,
        "deaths": run.deaths,
        "cleared": run.cleared,
        "assist": assists.any(),
    })
}
