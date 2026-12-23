//! The musical plan (10 sec 3–4.4): when actions happen and what kind they are. It depends on
//! the beats, the structure, the parameters and the `Shape` that physics and tile rules give it
//! (SPEC-NOTES 34b), and draws randomness only from `gen/motif`.

use crate::config::{Difficulty, GridKind, TileRules};
use mpe_core::time::sample_to_tick;
use mpe_core::{derive_seed, Pcg32, SR, TICK_HZ};
use serde_json::Value;
use std::collections::BTreeMap;

/// Height class of a motif slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Up,
    Flat,
    Down,
}

impl Class {
    pub const ALL: [Class; 3] = [Class::Up, Class::Flat, Class::Down];
    pub const WEIGHTS: [u32; 3] = [35, 30, 35];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verb {
    Gap,
    Rise,
    FallGap,
    HopHazard,
    Drop,
    AirJump,
}

impl Verb {
    /// Order of the weight columns in `config::DIFFICULTY`.
    pub const ALL: [Verb; 6] = [Verb::Gap, Verb::Rise, Verb::FallGap, Verb::HopHazard, Verb::Drop, Verb::AirJump];
    pub fn name(self) -> &'static str {
        match self {
            Verb::Gap => "gap",
            Verb::Rise => "rise",
            Verb::FallGap => "fall_gap",
            Verb::HopHazard => "hop_hazard",
            Verb::Drop => "drop",
            Verb::AirJump => "air_jump",
        }
    }
}

/// The song as the generator sees it, in samples and ticks.
#[derive(Debug, Clone)]
pub struct Song {
    pub beats: Vec<i64>,
    pub ticks: Vec<i64>,
    pub intensity: Vec<i64>,
    pub downbeat: Vec<bool>,
    /// `(sample, strength)` sorted by sample.
    pub onsets: Vec<(i64, i64)>,
    /// Strengths sorted ascending, for rank percentiles.
    strengths: Vec<i64>,
    pub free_regions: Vec<(i64, i64)>,
    /// Sample just after the music: the last beat plus one beat period, else the audio length.
    pub end_sample: i64,
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

fn pairs(v: &Value) -> Vec<(i64, i64)> {
    v.as_array()
        .map(|a| a.iter().filter_map(|p| Some((p.get(0)?.as_i64()?, p.get(1)?.as_i64()?))).collect())
        .unwrap_or_default()
}

impl Song {
    pub fn from_beats(b: &Value) -> Song {
        let mut beats = ints(&b["beats"]);
        beats.sort();
        beats.dedup();
        let n = beats.len();
        let ticks: Vec<i64> = beats.iter().map(|&s| sample_to_tick(s)).collect();
        let raw = ints(&b["beat_intensity"]);
        let intensity = (0..n).map(|i| raw.get(i).copied().unwrap_or(500).clamp(0, 1000)).collect();
        let mut downbeat = vec![false; n];
        for d in ints(&b["downbeats"]) {
            // Compared as u64: `as usize` would wrap a large index onto a real beat on 32-bit targets.
            if u64::try_from(d).is_ok_and(|d| d < n as u64) {
                downbeat[d as usize] = true;
            }
        }
        let mut onsets = pairs(&b["onsets"]);
        onsets.sort();
        let mut strengths: Vec<i64> = onsets.iter().map(|o| o.1).collect();
        strengths.sort();
        let mut free_regions = pairs(&b["free_regions"]);
        free_regions.sort();
        let frames = b["audio"]["canonical_frames"].as_i64().unwrap_or(0);
        // Saturating: imported artifacts may carry any i64; `generate` refuses such spans.
        let end_sample = if n >= 2 {
            beats[n - 1].saturating_add(beats[n - 1].saturating_sub(beats[n - 2]))
        } else if n == 1 {
            beats[0].saturating_add(SR / 2)
        } else {
            frames.max(SR)
        };
        Song { beats, ticks, intensity, downbeat, onsets, strengths, free_regions, end_sample }
    }

    pub fn n(&self) -> usize {
        self.beats.len()
    }

    /// Rank percentile (permille) of an onset strength in this song.
    pub fn rank(&self, v: i64) -> i64 {
        if self.strengths.is_empty() {
            return 0;
        }
        let le = self.strengths.partition_point(|&s| s <= v) as i64;
        mpe_core::decimal::round_div64(1000 * le, self.strengths.len() as i64)
    }

    /// `o(g)`: rank of the strongest onset within ±20 ms of `sample`, or 0.
    pub fn onset_rank_near(&self, sample: i64) -> i64 {
        let w = SR / 50;
        let lo = self.onsets.partition_point(|o| o.0 < sample - w);
        let best = self.onsets[lo..].iter().take_while(|o| o.0 <= sample + w).map(|o| o.1).max();
        best.map(|v| self.rank(v)).unwrap_or(0)
    }

    pub fn in_free_region(&self, sample: i64) -> bool {
        self.free_regions.iter().any(|&(a, b)| sample >= a && sample < b)
    }

    /// Sample of grid point `k/n` between beat `b` and `b + 1`.
    pub fn sub_sample(&self, b: usize, k: i64, n: i64) -> i64 {
        let a = self.beats[b];
        let d = self.beats[b + 1] - a;
        a + mpe_core::decimal::round_div64(k * d, n)
    }

    /// Ticks of one beat at beat `b` (the following interval, else the previous one).
    pub fn beat_ticks(&self, b: usize) -> i64 {
        let n = self.n();
        if n < 2 {
            return TICK_HZ / 2;
        }
        let b = b.min(n - 1);
        if b + 1 < n {
            self.ticks[b + 1] - self.ticks[b]
        } else {
            self.ticks[b] - self.ticks[b - 1]
        }
    }
}

/// The section functions a structure may guess (structure schema, `function_guess`).
pub const FUNCTIONS: [&str; 7] = ["intro", "verse", "chorus", "bridge", "breakdown", "solo", "outro"];

/// A section of the structure resolved to beats.
#[derive(Debug, Clone)]
pub struct Section {
    pub index: usize,
    pub label: String,
    pub label_index: u32,
    pub repeat_index: u32,
    pub intensity: i64,
    /// The structure's `function_guess` (intro, verse, chorus…), which tileset zones may name
    /// beside the label (11 sec 6, SPEC-NOTES 45m).
    pub function: Option<String>,
    pub free_play: bool,
    pub start_beat: usize,
    pub end_beat: usize,
    pub start_sample: i64,
    pub end_sample: i64,
    /// `(start_beat, end_beat)` of each phrase.
    pub phrases: Vec<(usize, usize)>,
}

/// Bar position of every beat: `(bar start beat, meter)`.
#[derive(Debug, Clone)]
pub struct Bars {
    pub of_beat: Vec<(usize, usize)>,
}

/// An imported count or index, bounded by `len` while still `u64`: `as usize` truncates on 32-bit
/// targets, so an unbounded cast could resolve the same artifact differently there. Callers pass a
/// `len` at and past which every value gives the same result.
pub fn bounded(v: u64, len: usize) -> usize {
    v.min(len as u64) as usize
}

/// Resolve the structure against the beats. A structure that does not fit (no sections, bad
/// indexes) becomes one section over the whole song, and a song with no beats is one
/// free-play section.
pub fn sections(song: &Song, st: &Value) -> (Vec<Section>, Bars) {
    let n = song.n();
    let bars_v: Vec<(usize, usize)> = st["bars"]
        .as_array()
        .map(|a| {
            a.iter()
                // Every use treats a start at or past the last beat alike, and every meter above
                // `2n + 1` alike (bar offsets, half-bar check, one-bar lookups, `b % meter`).
                .filter_map(|b| {
                    Some((bounded(b["start_beat"].as_u64()?, n), bounded(b["meter"].as_u64()?.max(1), 2 * n + 2)))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut of_beat = vec![(0usize, 4usize); n];
    let mut fallback_meter = 4;
    for (i, &(sb, m)) in bars_v.iter().enumerate() {
        let eb = bars_v.get(i + 1).map(|b| b.0).unwrap_or(n).min(n);
        for slot in of_beat.iter_mut().take(eb).skip(sb.min(n)) {
            *slot = (sb, m);
        }
        fallback_meter = m;
    }
    if bars_v.is_empty() || bars_v[0].0 > 0 {
        // Beats before the first bar: count bars of `fallback_meter` from beat 0.
        let first = bars_v.first().map(|b| b.0).unwrap_or(n).min(n);
        for (b, slot) in of_beat.iter_mut().enumerate().take(first) {
            *slot = (b - b % fallback_meter, fallback_meter);
        }
    }
    let phrases_v: Vec<(usize, usize)> = st["phrases"]
        .as_array()
        .map(|a| {
            // Bar indexes at or past `bars_v.len()` resolve alike (`bar_beat` gives `None`).
            let nb = bars_v.len();
            a.iter()
                .filter_map(|p| Some((bounded(p["start_bar"].as_u64()?, nb), bounded(p["bars"].as_u64()?, nb))))
                .collect()
        })
        .unwrap_or_default();
    let bar_beat = |bar: usize| -> Option<usize> { bars_v.get(bar).map(|b| b.0.min(n)) };
    let phrase_beats = |p: usize| -> Option<(usize, usize)> {
        let (sb, nb) = *phrases_v.get(p)?;
        let a = bar_beat(sb)?;
        let b = bar_beat(sb + nb).unwrap_or(n);
        Some((a, b.max(a)))
    };
    let mut out = Vec::new();
    let secs = st["sections"].as_array().cloned().unwrap_or_default();
    let mut ok = !secs.is_empty() && n > 0;
    for (i, s) in secs.iter().enumerate() {
        let (Some(sp), Some(np)) = (s["start_phrase"].as_u64(), s["phrases"].as_u64()) else {
            ok = false;
            break;
        };
        // Imported counts can be huge: only indexes below `phrases_v.len()` resolve.
        let (sp, np) = (bounded(sp, phrases_v.len()), bounded(np.max(1), phrases_v.len()));
        let mut ph = Vec::new();
        // A phrase that resolves to no beats (two bars starting on the same beat) is dropped;
        // a section left with none takes the whole-song fallback (SPEC-NOTES 34i).
        for p in sp..(sp + np).min(phrases_v.len()) {
            if let Some(pb) = phrase_beats(p).filter(|&(a, b)| b > a) {
                ph.push(pb);
            }
        }
        if ph.is_empty() {
            ok = false;
            break;
        }
        let start_beat = ph[0].0;
        out.push(Section {
            index: i,
            label: s["label"].as_str().unwrap_or("A").to_string(),
            label_index: s["label_index"].as_u64().unwrap_or(0).min(1 << 20) as u32,
            repeat_index: s["repeat_index"].as_u64().unwrap_or(0).min(255) as u32,
            intensity: s["intensity"].as_i64().unwrap_or(500).clamp(0, 1000),
            function: s["function_guess"].as_str().filter(|f| FUNCTIONS.contains(f)).map(String::from),
            free_play: s["free_play"].as_bool().unwrap_or(false),
            start_beat,
            end_beat: 0,
            start_sample: 0,
            end_sample: 0,
            phrases: ph,
        });
    }
    if ok {
        out.sort_by_key(|s| s.start_beat);
        for i in 0..out.len() {
            if i > 0 && out[i].start_beat <= out[i - 1].start_beat {
                ok = false;
            }
        }
        // A section at or past the last beat (a structure from a longer analysis) has no beats.
        if out.last().is_some_and(|s| s.start_beat >= n) {
            ok = false;
        }
    }
    if !ok || out.is_empty() {
        out = vec![whole_song(song)];
    } else {
        // The first section starts with the music; sections run to the next one.
        out[0].start_beat = 0;
        out[0].phrases[0].0 = 0;
        let k = out.len();
        for i in 0..k {
            let end = if i + 1 < k { out[i + 1].start_beat } else { n };
            out[i].end_beat = end;
            if let Some(last) = out[i].phrases.last_mut() {
                last.1 = end;
            }
            out[i].phrases.retain(|p| p.0 < end);
            for p in out[i].phrases.iter_mut() {
                p.1 = p.1.min(end);
            }
        }
    }
    for i in 0..out.len() {
        out[i].index = i;
        out[i].start_sample = if n == 0 {
            0
        } else if i == 0 {
            song.beats[0]
        } else {
            song.beats[out[i].start_beat]
        };
        out[i].end_sample = if i + 1 < out.len() { song.beats[out[i + 1].start_beat] } else { song.end_sample };
    }
    (out, Bars { of_beat })
}

fn whole_song(song: &Song) -> Section {
    let n = song.n();
    Section {
        index: 0,
        label: "A".into(),
        label_index: 0,
        repeat_index: 0,
        intensity: if n == 0 { 0 } else { song.intensity.iter().sum::<i64>() / n as i64 },
        function: None,
        free_play: n == 0,
        start_beat: 0,
        end_beat: n,
        start_sample: 0,
        end_sample: song.end_sample,
        phrases: vec![(0, n)],
    }
}

/// One grid point (10 sec 2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub tick: i64,
    pub sample: i64,
    pub beat: usize,
    /// 1 on the beat, 2 on a half beat, 4 on a quarter beat; 0 in free play.
    pub sub: u8,
    /// Metrical weight, permille.
    pub mu: i64,
    /// Salience `S(g)`, permille.
    pub sal: i64,
    pub slot: u32,
    pub phrase: usize,
    pub free: bool,
}

/// A planned action: a chosen point with its motif verb and height class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned {
    pub p: Point,
    pub section: usize,
    pub verb: Verb,
    pub class: Class,
    /// Last action of its rhythm group.
    pub group_end: bool,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub sections: Vec<Section>,
    pub actions: Vec<Planned>,
    /// Every grid tick of the difficulty row, sorted, for landing targets.
    pub grid_ticks: Vec<i64>,
    /// Tick of every beat.
    pub beat_ticks: Vec<i64>,
    pub min_spacing: i64,
    pub start_tick: i64,
    pub end_tick: i64,
    /// Motif of each label index: slot -> (verb, class) of its first occurrence.
    pub motifs: BTreeMap<u32, BTreeMap<u32, (Verb, Class)>>,
    /// With a transfer: `(actions copied from a studio action, actions in aligned bars)`.
    pub transferred: Option<(usize, usize)>,
    /// The actions the level holds, once generated: those placed, with the verb and height
    /// class they were placed with (a flat fallback as a level-height gap). A live level copies these from its
    /// studio level, not the plan's (10 sec 7, SPEC-NOTES 95d). `None` in a plan not yet built.
    pub placed: Option<Vec<Planned>>,
}

/// Everything the plan takes from the physics profile and the tile rules: `Δmin` (10 sec 3.3)
/// and the motif verb weights (10 sec 3.5). The plan sees physics and rules only through this,
/// and `plan_key` carries whatever part of it they changed (SPEC-NOTES 34b).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// `Δmin = max(ceil(R / ρ), min_flight + 2)` ticks.
    pub min_spacing: i64,
    /// Motif verb weights after the rules' and physics' prerequisites (`verb_weights`).
    pub weights: [u32; 6],
    /// Ticks from the level start until the golden runner reaches run speed: no action before
    /// it (SPEC-NOTES 34j).
    pub settle_ticks: i64,
}

impl Shape {
    /// `min_flight` is the landing tick of the 1-tick-hold jump at Δy = 0.
    pub fn new(diff: &Difficulty, rules: &TileRules, min_flight: i64, air_jumps: bool, settle_ticks: i64) -> Shape {
        Shape {
            min_spacing: rate_spacing(diff).max(min_flight.saturating_add(2)),
            weights: verb_weights(diff, rules, air_jumps),
            settle_ticks,
        }
    }

    /// The shape when neither physics nor rules bind: `Δmin` from the action rate alone and every
    /// verb the difficulty row allows. A function of the difficulty row only.
    pub fn unbound(diff: &Difficulty) -> Shape {
        let mut rules = TileRules::default_for("");
        rules.allow_hazards = true;
        Shape { min_spacing: rate_spacing(diff), weights: verb_weights(diff, &rules, true), settle_ticks: 0 }
    }
}

/// `ceil(R / ρ)`: the rate term of `Δmin`.
fn rate_spacing(diff: &Difficulty) -> i64 {
    ceil_div(TICK_HZ * 1000, diff.rate_milli.max(1))
}

pub struct PlanInputs<'a> {
    pub song: &'a Song,
    pub structure: &'a Value,
    pub diff: Difficulty,
    pub plan_key: &'a str,
    /// The physics- and rules-dependent part of the plan; build it with `Shape::new`.
    pub shape: Shape,
    /// Live-version transfer from a studio plan (10 sec 7).
    pub transfer: Option<&'a TransferPlan>,
}

/// What a live take borrows from its studio level (10 sec 7), resolved to bars.
#[derive(Debug, Clone, Default)]
pub struct TransferPlan {
    /// For every live bar (structure order), the (first) studio bar it is aligned to.
    pub pair: Vec<Option<usize>>,
    /// For every live bar that is not one whole studio bar (1:2 or 2:1 beat ratio): the first
    /// studio beat it covers and how many studio beats.
    pub span: Vec<Option<(usize, usize)>>,
    /// Studio actions by studio bar: slot within the bar -> (verb, class).
    pub studio_bar: BTreeMap<usize, BTreeMap<u32, (Verb, Class)>>,
    /// Label index of every studio bar.
    pub studio_label: Vec<u32>,
    /// The studio plan's motifs by label index.
    pub studio_motifs: BTreeMap<u32, BTreeMap<u32, (Verb, Class)>>,
    /// Start beat of every studio bar.
    pub studio_starts: Vec<usize>,
}

impl TransferPlan {
    /// The studio bar and slot in the bar at the same point of the music as `slot` in live bar
    /// `live_bar` (`live_meter` beats). In a whole studio bar that is the same slot (SPEC-NOTES
    /// 93); across a span the position scales by its beat count over the live bar's, and a point
    /// between two studio grid points has none (SPEC-NOTES 95b).
    pub fn studio_slot(&self, live_bar: usize, live_meter: usize, slot: u32) -> Option<(usize, u32)> {
        let sb = (*self.pair.get(live_bar)?)?;
        let s = slot_in_bar(slot) as usize;
        let Some((first, n)) = self.span.get(live_bar).copied().flatten() else {
            return Some((sb, s as u32));
        };
        let (x, m) = (s * n, live_meter.max(1));
        if !x.is_multiple_of(m) {
            return None;
        }
        let q = first * 4 + x / m;
        let bar = bar_of(&self.studio_starts, q / 4)?;
        let pos = (q / 4 - self.studio_starts[bar]).min(15);
        Some((bar, (pos * 4 + q % 4) as u32))
    }
}

/// Bar start beats from a structure artifact.
pub fn bar_starts(st: &Value) -> Vec<usize> {
    st["bars"]
        .as_array()
        .map(|a| a.iter().filter_map(|b| Some(b["start_beat"].as_u64()? as usize)).collect())
        .unwrap_or_default()
}

/// The bar (index into `starts`) holding `beat`, if any.
pub fn bar_of(starts: &[usize], beat: usize) -> Option<usize> {
    let k = starts.partition_point(|&s| s <= beat);
    k.checked_sub(1)
}

/// Slot within its bar (the bar offset stripped).
pub fn slot_in_bar(slot: u32) -> u32 {
    slot % 64
}

/// Where `p` falls in its bar, as a slot within the bar (`beat in bar * 4 + quarter`), read from
/// its beat and subdivision so that judged and free-play points compare at the same point of the
/// music. A judged point's `slot` already encodes that; a free-play point's `slot` only counts its
/// place in the free region, so one on a beat takes that beat's position and one between beats
/// has none (SPEC-NOTES 95c).
pub fn bar_slot(p: &Point, starts: &[usize], beat_ticks: &[i64]) -> Option<u32> {
    if p.sub != 0 {
        return Some(slot_in_bar(p.slot));
    }
    if beat_ticks.get(p.beat) != Some(&p.tick) {
        return None;
    }
    let bar = bar_of(starts, p.beat)?;
    Some(((p.beat - starts[bar]).min(15) * 4) as u32)
}

fn ceil_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b) + i64::from(a.rem_euclid(b) != 0)
}

fn mu_of_beat(song: &Song, bars: &Bars, b: usize) -> i64 {
    let (bs, m) = bars.of_beat.get(b).copied().unwrap_or((b, 4));
    if song.downbeat.get(b).copied().unwrap_or(false) || b == bs {
        1000
    } else if m % 2 == 0 && b - bs == m / 2 {
        750
    } else {
        500
    }
}

pub fn salience(mu: i64, o: i64, i: i64) -> i64 {
    mpe_core::decimal::round_div64(500 * mu + 350 * o + 150 * i, 1000)
}

/// Section tempo above 140 BPM, from the median beat interval.
fn faster_than_140(song: &Song, a: usize, b: usize) -> bool {
    if b <= a + 1 {
        return false;
    }
    let mut ibi: Vec<i64> = (a..b - 1).map(|i| song.beats[i + 1] - song.beats[i]).collect();
    ibi.sort();
    let med = ibi[ibi.len() / 2];
    // 60 / 140 s in samples: 9450.
    med * 140 < 60 * SR
}

/// Candidate points of one section before selection.
fn section_grid(
    inp: &PlanInputs,
    sec: &Section,
    bars: &Bars,
    phrase_base: usize,
    all_ticks: &mut Vec<i64>,
) -> Vec<Point> {
    let song = inp.song;
    let mut pts = Vec::new();
    let thin = inp.diff.grid == GridKind::BeatsThinned && faster_than_140(song, sec.start_beat, sec.end_beat);
    let halves = match inp.diff.grid {
        GridKind::Half | GridKind::HalfQuarterOnsets => true,
        GridKind::BeatsHalfWhenIntense => sec.intensity >= 700,
        _ => false,
    };
    let quarters = inp.diff.grid == GridKind::HalfQuarterOnsets;
    for (pi, &(pa, pb)) in sec.phrases.iter().enumerate() {
        let phrase_bar0 = bars.of_beat.get(pa).map(|x| x.0).unwrap_or(pa);
        for b in pa..pb {
            let (bar_start, meter) = bars.of_beat.get(b).copied().unwrap_or((b, 4));
            // Bar offset within the phrase, counted in bars of this meter.
            let bar_off = ((bar_start.saturating_sub(phrase_bar0)) / meter.max(1)).min(63) as u32;
            let pos = (b - bar_start).min(15) as u32;
            let free_sec = sec.free_play;
            let push = |sample: i64, sub: u8, q: u32, mu: i64, pts: &mut Vec<Point>| {
                let tick = sample_to_tick(sample);
                let o = song.onset_rank_near(sample);
                let sal = salience(mu, o, song.intensity[b]);
                pts.push(Point {
                    tick,
                    sample,
                    beat: b,
                    sub,
                    mu,
                    sal,
                    slot: bar_off * 64 + pos * 4 + q,
                    phrase: phrase_base + pi,
                    free: free_sec || song.in_free_region(sample),
                });
            };
            let on_beat = !thin || (b - sec.start_beat).is_multiple_of(2);
            if on_beat {
                push(song.beats[b], 1, 0, mu_of_beat(song, bars, b), &mut pts);
            }
            all_ticks.push(song.ticks[b]);
            if b + 1 < song.n() {
                if halves {
                    let s = song.sub_sample(b, 1, 2);
                    push(s, 2, 2, 250, &mut pts);
                    all_ticks.push(sample_to_tick(s));
                }
                if quarters {
                    for k in [1i64, 3] {
                        let s = song.sub_sample(b, k, 4);
                        // 10 sec 3.1 "quarter beats on onsets with salience >= 900": read as onset rank.
                        if song.onset_rank_near(s) >= 900 {
                            push(s, 4, k as u32, 125, &mut pts);
                            all_ticks.push(sample_to_tick(s));
                        }
                    }
                }
            }
        }
    }
    pts
}

/// Free-play points (10 sec 4.4): every second beat, else one per `max(1 s, Δmin)`.
fn free_points(inp: &PlanInputs, a_sample: i64, b_sample: i64, spacing: i64, phrase: usize) -> Vec<Point> {
    let song = inp.song;
    let lo = song.beats.partition_point(|&s| s < a_sample);
    let hi = song.beats.partition_point(|&s| s < b_sample);
    let mut pts = Vec::new();
    if hi > lo + 1 {
        for b in (lo..hi).step_by(2) {
            pts.push(Point {
                tick: song.ticks[b],
                sample: song.beats[b],
                beat: b,
                sub: 0,
                mu: 500,
                sal: 500,
                slot: ((b - lo) as u32).min(4095),
                phrase,
                free: true,
            });
        }
    } else {
        let step = spacing.max(TICK_HZ);
        let (t0, t1) = (sample_to_tick(a_sample), sample_to_tick(b_sample));
        let mut t = t0;
        let mut k = 0u32;
        while t < t1 {
            let s = mpe_core::time::tick_to_sample(t);
            let beat = song.beats.partition_point(|&x| x <= s).saturating_sub(1);
            pts.push(Point {
                tick: t,
                sample: s,
                beat,
                sub: 0,
                mu: 500,
                sal: 500,
                slot: k.min(4095),
                phrase,
                free: true,
            });
            t += step;
            k += 1;
        }
    }
    pts
}

/// Allowed verb weights for a difficulty row and the rules (prerequisites zeroed).
pub fn verb_weights(diff: &Difficulty, rules: &TileRules, air_jumps: bool) -> [u32; 6] {
    let mut w = diff.weights;
    if !(rules.allow_hazards && diff.hazards) {
        w[3] = 0;
    }
    // Air jumps (10 sec 5.6, [speculative]) are not generated in this version.
    let _ = air_jumps;
    w[5] = 0;
    w
}

fn draw(rng: &mut Pcg32, w: &[u32; 6]) -> (Verb, Class) {
    let v = Verb::ALL[rng.weighted(w)];
    let c = Class::ALL[rng.weighted(&Class::WEIGHTS)];
    (v, c)
}

/// `(start_tick, end_tick)` of the level (10 sec 4.3).
pub fn span(song: &Song) -> (i64, i64) {
    let start_tick = if song.n() > 0 { (song.ticks[0] - TICK_HZ).max(0) } else { 0 };
    (start_tick, sample_to_tick(song.end_sample))
}

/// First tick a section may hold an action, before the runner's settle time: its landing pad
/// (nothing before the section's second beat), and for the first section the intro run.
fn section_earliest(song: &Song, sec: &Section, bars: &Bars) -> i64 {
    let r = TICK_HZ;
    let (start_tick, end_tick) = span(song);
    // With no second beat (a beatless song is one free-play section) the pad is one default
    // beat after the section start, so free play still gets its time-based points.
    let pad_end = if sec.start_beat + 1 < song.n() {
        song.ticks[sec.start_beat + 1]
    } else {
        sample_to_tick(sec.start_sample) + song.beat_ticks(sec.start_beat)
    };
    let mut earliest = pad_end;
    if sec.index == 0 {
        // Intro run: max(2 s, one bar); without beats there is no bar.
        let bar = if song.n() > 0 {
            let (bs, m) = bars.of_beat[0];
            song.ticks.get(bs + m).copied().unwrap_or(end_tick) - song.ticks[bs]
        } else {
            0
        };
        earliest = earliest.max(start_tick + (2 * r).max(bar));
    }
    earliest
}

/// Ticks after the level start before which no section may hold an action anyway. A runner
/// that settles by then plans exactly as one that settles at once, so `keys` names the settle
/// time only when it is later (SPEC-NOTES 34j).
pub fn settle_free_ticks(song: &Song, structure: &Value) -> i64 {
    let (secs, bars) = sections(song, structure);
    let (start_tick, _) = span(song);
    secs.iter().map(|sec| section_earliest(song, sec, &bars)).min().map(|e| e - start_tick).unwrap_or(0)
}

/// Build the plan.
pub fn plan(inp: &PlanInputs) -> Plan {
    let song = inp.song;
    let (sections, bars) = sections(song, inp.structure);
    let r = TICK_HZ;
    let min_spacing = inp.shape.min_spacing;
    let (start_tick, end_tick) = span(song);
    let mut grid_ticks = Vec::new();
    let mut chosen: Vec<(Point, usize)> = Vec::new();
    let mut phrase_base = 0;
    for sec in &sections {
        let mut pts = section_grid(inp, sec, &bars, phrase_base, &mut grid_ticks);
        // Nothing airborne before the runner is at run speed: `X(t)` keeps ground acceleration,
        // a body in the air takes the air acceleration (SPEC-NOTES 34j).
        let earliest = section_earliest(song, sec, &bars).max(start_tick.saturating_add(inp.shape.settle_ticks));
        let mut latest = sample_to_tick(sec.end_sample) - min_spacing;
        if sec.index + 1 == sections.len() {
            // Room for the last landing before the goal (the geometry treats the goal as the next action).
            latest = end_tick - r / 4 - min_spacing;
        }
        pts.retain(|p| p.tick >= earliest && p.tick <= latest && !p.free);
        // Free play: the whole section, or the free regions inside it.
        let mut free = Vec::new();
        if sec.free_play {
            free.extend(free_points(inp, sec.start_sample, sec.end_sample, min_spacing, phrase_base));
        } else {
            for &(a, b) in &song.free_regions {
                let (a, b) = (a.max(sec.start_sample), b.min(sec.end_sample));
                if b > a {
                    free.extend(free_points(inp, a, b, min_spacing, phrase_base));
                }
            }
        }
        free.retain(|p| p.tick >= earliest && p.tick <= latest);
        pts.extend(free);
        // Target count and greedy selection by salience (10 sec 3.3).
        let d_samples = (sec.end_sample - sec.start_sample).max(0) as i128;
        let num = inp.diff.rate_milli as i128 * (400_000 + 600 * sec.intensity as i128) * d_samples;
        let n_s = (num / (1_000_000_000i128 * SR as i128)) as usize;
        pts.sort_by_key(|p| (-p.sal, p.tick));
        let mut take: Vec<Point> = Vec::new();
        for p in pts {
            if take.len() >= n_s {
                break;
            }
            if take.iter().all(|q| (q.tick - p.tick).abs() >= min_spacing) {
                take.push(p);
            }
        }
        take.sort_by_key(|p| p.tick);
        // Rhythm groups: split an overfull phrase at its weakest middle point (10 sec 3.4).
        let rho_eff_milli = inp.diff.rate_milli * (400 + 600 * sec.intensity / 1000) / 1000;
        let cap = ceil_div(rho_eff_milli * 8, 1000).max(1) as usize;
        let mut kept = Vec::new();
        for (pi, &(pa, pb)) in sec.phrases.iter().enumerate() {
            let ph: Vec<Point> = take.iter().copied().filter(|p| p.phrase == phrase_base + pi).collect();
            if ph.len() > cap && pa < pb.min(song.n()) {
                let mid = (song.ticks[pa] + song.ticks[pb.min(song.n()) - 1]) / 2;
                let drop =
                    (0..ph.len()).min_by_key(|&i| (ph[i].sal, (ph[i].tick - mid).abs(), ph[i].tick)).unwrap_or(0);
                for (i, p) in ph.iter().enumerate() {
                    if i != drop {
                        // Points after the dropped one form a second group.
                        let mut q = *p;
                        if i > drop {
                            q.phrase += 1 << 16;
                        }
                        kept.push(q);
                    }
                }
            } else {
                kept.extend(ph);
            }
        }
        // Points not inside any phrase (free play) keep their own group.
        kept.extend(
            take.iter().copied().filter(|p| p.phrase < phrase_base || p.phrase >= phrase_base + sec.phrases.len()),
        );
        kept.sort_by_key(|p| p.tick);
        kept.dedup_by_key(|p| p.tick);
        for p in kept {
            chosen.push((p, sec.index));
        }
        phrase_base += sec.phrases.len().max(1);
    }
    grid_ticks.sort();
    grid_ticks.dedup();
    // Global spacing and one beat of flat running between groups.
    let mut acts: Vec<(Point, usize)> = Vec::new();
    // A point displaces the actions it is too close to only when it outranks every one of them;
    // each pop leaves a new predecessor, which is checked in turn (SPEC-NOTES 34d).
    let beat = |p: &Point| song.beat_ticks(p.beat);
    for (p, s) in chosen {
        let mut keep = Some(acts.len());
        while let Some(k) = keep.filter(|&k| k > 0) {
            let q = acts[k - 1].0;
            let need = if q.phrase != p.phrase { min_spacing + beat(&p) } else { min_spacing };
            if p.tick - q.tick >= need {
                break;
            }
            keep = if p.sal > q.sal { Some(k - 1) } else { None };
        }
        if let Some(k) = keep {
            acts.truncate(k);
            acts.push((p, s));
        }
    }
    // Motifs (10 sec 3.5).
    let w = inp.shape.weights;
    let mut motifs: BTreeMap<u32, BTreeMap<u32, (Verb, Class)>> = BTreeMap::new();
    let mut per_section: Vec<BTreeMap<u32, (Verb, Class)>> = vec![BTreeMap::new(); sections.len()];
    let mut order: Vec<usize> = (0..sections.len()).collect();
    order.sort_by_key(|&i| (sections[i].repeat_index, i));
    // Transfer: live label index -> studio label index, by majority over aligned bars, ties to
    // the smaller studio label index (08 sec 4.5).
    let starts = bar_starts(inp.structure);
    let mut label_to: BTreeMap<u32, u32> = BTreeMap::new();
    if let Some(t) = inp.transfer {
        let mut votes: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for sec in &sections {
            for (bi, &sb) in starts.iter().enumerate() {
                if sb >= sec.start_beat && sb < sec.end_beat {
                    if let Some(Some(st)) = t.pair.get(bi) {
                        if let Some(&sl) = t.studio_label.get(*st) {
                            *votes.entry((sec.label_index, sl)).or_default() += 1;
                        }
                    }
                }
            }
        }
        for (&(li, sl), &v) in &votes {
            let better = match label_to.get(&li) {
                None => true,
                Some(&cur) => v > votes[&(li, cur)],
            };
            if better {
                label_to.insert(li, sl);
            }
        }
    }
    for &si in &order {
        let sec = &sections[si];
        let slots: std::collections::BTreeSet<u32> =
            acts.iter().filter(|(_, s)| *s == si).map(|(p, _)| p.slot).collect();
        let li = sec.label_index;
        let base = motifs.get(&li).cloned();
        let m = match base {
            None => {
                let mut rng = Pcg32::from_seed(derive_seed(inp.plan_key, "gen/motif", li.saturating_mul(256)));
                // A mapped label starts from the studio label's motif (10 sec 7 step 3).
                let studio = label_to.get(&li).and_then(|sl| inp.transfer.and_then(|t| t.studio_motifs.get(sl)));
                let m: BTreeMap<u32, (Verb, Class)> = slots
                    .iter()
                    .map(|&s| {
                        let st = studio.and_then(|m| m.get(&s).copied()).filter(|&(v, _)| w[v as usize] > 0);
                        (s, st.unwrap_or_else(|| draw(&mut rng, &w)))
                    })
                    .collect();
                motifs.insert(li, m.clone());
                m
            }
            Some(base) => {
                let r = sec.repeat_index.max(1);
                let mut rng = Pcg32::from_seed(derive_seed(inp.plan_key, "gen/motif", li.saturating_mul(256) + r));
                let mut m = base.clone();
                let keys: Vec<u32> = base.keys().copied().collect();
                let p = 150 + 50 * inp.diff.level as u32;
                for block in keys.chunks(4) {
                    if rng.below(1000) < p {
                        let s = block[rng.below(block.len() as u32) as usize];
                        let (v, c) = m[&s];
                        let swappable = matches!(v, Verb::Gap | Verb::HopHazard) && w[0] > 0 && w[3] > 0;
                        if swappable && rng.below(2) == 1 {
                            let nv = if v == Verb::Gap { Verb::HopHazard } else { Verb::Gap };
                            m.insert(s, (nv, c));
                        } else {
                            let others: Vec<Class> = Class::ALL.iter().copied().filter(|&x| x != c).collect();
                            m.insert(s, (v, others[rng.below(2) as usize]));
                        }
                    }
                }
                for &s in &slots {
                    m.entry(s).or_insert_with(|| draw(&mut rng, &w));
                }
                // Grow the label's motif so later repeats share new slots too.
                if let Some(bm) = motifs.get_mut(&li) {
                    for &s in &slots {
                        bm.entry(s).or_insert(m[&s]);
                    }
                }
                m
            }
        };
        per_section[si] = m;
    }
    let mut actions = Vec::with_capacity(acts.len());
    let mut moved = (0usize, 0usize);
    for (i, &(p, s)) in acts.iter().enumerate() {
        let (mut verb, mut class) = per_section[s].get(&p.slot).copied().unwrap_or((Verb::Gap, Class::Flat));
        // An aligned bar copies the studio action at the same point (10 sec 7 step 2; SPEC-NOTES 93, 96).
        if let Some(t) = inp.transfer {
            let lb = bar_of(&starts, p.beat).filter(|&b| t.pair.get(b).copied().flatten().is_some());
            if let Some(lb) = lb {
                moved.1 += 1;
                let meter = bars.of_beat.get(p.beat).map_or(4, |x| x.1);
                let at = bar_slot(&p, &starts, &song.ticks).and_then(|s| t.studio_slot(lb, meter, s));
                if let Some(&(v, c)) = at.and_then(|(b, s)| t.studio_bar.get(&b)?.get(&s)) {
                    if w[v as usize] > 0 {
                        verb = v;
                        class = c;
                        moved.0 += 1;
                    }
                }
            }
        }
        let group_end = acts.get(i + 1).is_none_or(|(q, _)| q.phrase != p.phrase);
        actions.push(Planned { p, section: s, verb, class, group_end });
    }
    Plan {
        sections,
        actions,
        grid_ticks,
        beat_ticks: song.ticks.clone(),
        min_spacing,
        start_tick,
        end_tick,
        motifs,
        transferred: inp.transfer.map(|_| moved),
        placed: None,
    }
}
