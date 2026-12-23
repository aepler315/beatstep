//! Tier 2.2 of the test corpus (spec 14 sec 2.2): songs built from a form string such as
//! `ABABCB` or `IVCVCBCCO`, with exact ground truth for beats, bars, phrases, sections and
//! labels. Each form letter gets its own drum pattern, bass rhythm, chord progression, lead
//! motif and patch drawn from the seed. A part's phrases are all 4 bars, or all 8 now and
//! then, with an occasional 2-bar tag on its last 4-bar phrase; a phrase opens with a cymbal
//! and its last bar ends in a drum fill. An optional key change of +1 or +2 semitones on the last chorus tests
//! transposition invariance.
//!
//! The spec names a Python script; this is a Rust port so the corpus renders in a fraction of
//! the time inside `cargo test`, with the same deterministic float helpers the engine uses.
//! Audio is rendered straight at the canonical 22 050 Hz.

use mpe_core::{dmath, pcg::Pcg32, SR};
use serde_json::{json, Value};

const TWO_PI: f64 = 2.0 * core::f64::consts::PI;

/// Forms used by the corpus. Letters are the song's own names for its parts; truth labels are
/// re-lettered `A, B, …` by first appearance.
pub const FORMS: &[&str] = &[
    "ABABCB",
    "AABA",
    "IVCVCBCCO",
    "ABAB",
    "IAABABO",
    "ABCABC",
    "AABB",
    "IVCVCO",
    "ABACABA",
    "IABABCBO",
    "VCVCBC",
    "AABAB",
    "ABCBAC",
    "IVVCVVCCO",
];

#[derive(Debug, Clone)]
pub struct Truth {
    pub seed: u64,
    pub form: String,
    pub bpm: f64,
    pub meter: usize,
    /// Beat times in canonical samples.
    pub beats: Vec<i64>,
    /// Indexes into `beats`.
    pub downbeats: Vec<usize>,
    /// `(start_beat, meter)`.
    pub bars: Vec<(usize, usize)>,
    /// `(start_bar, bars)`.
    pub phrases: Vec<(usize, usize)>,
    /// `(start_phrase, phrases, label)`, labels re-lettered by first appearance.
    pub sections: Vec<(usize, usize, String)>,
    /// Semitones added to the last occurrence of the chorus letter (0 when none).
    pub key_change: i32,
    /// Index of the transposed section, if any.
    pub transposed_section: Option<usize>,
}

impl Truth {
    pub fn to_json(&self) -> Value {
        json!({
            "seed": self.seed, "form": self.form, "bpm": self.bpm, "meter": self.meter,
            "beats": self.beats, "downbeats": self.downbeats,
            "bars": self.bars.iter().map(|&(b, m)| json!({"start_beat": b, "meter": m})).collect::<Vec<_>>(),
            "phrases": self.phrases.iter().map(|&(s, n)| json!({"start_bar": s, "bars": n})).collect::<Vec<_>>(),
            "sections": self.sections.iter().map(|(s, n, l)| json!({"start_phrase": s, "phrases": n, "label": l})).collect::<Vec<_>>(),
            "key_change": self.key_change, "transposed_section": self.transposed_section,
        })
    }

    /// Sample time of the start of bar `k` (the song end for `k == bars.len()`).
    pub fn bar_sample(&self, k: usize, total: i64) -> i64 {
        match self.bars.get(k) {
            Some(&(b, _)) => self.beats[b],
            None => total,
        }
    }
}

pub struct Song {
    pub pcm: Vec<f32>,
    pub truth: Truth,
}

/// Per-letter material.
#[derive(Clone)]
struct Part {
    /// Phrase lengths in bars.
    layout: Vec<usize>,
    kick: Vec<bool>,
    snare: Vec<bool>,
    hat: Vec<bool>,
    bass_steps: Vec<bool>,
    /// Scale degrees (0..6) of the 4-chord progression.
    prog: [usize; 4],
    /// One-bar motif: `(step, scale degree, octave offset)`.
    motif: Vec<(usize, usize, i32)>,
    chord_harm: usize,
    lead_harm: usize,
    bass_harm: usize,
    level: f64,
    lead_decay: f64,
}

const MAJOR: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
const PROGS: [[usize; 4]; 10] = [
    [0, 5, 3, 4],
    [0, 4, 5, 3],
    [5, 3, 0, 4],
    [1, 4, 0, 0],
    [3, 4, 2, 5],
    [0, 3, 0, 4],
    [5, 4, 3, 4],
    [2, 5, 1, 4],
    [3, 0, 4, 5],
    [0, 2, 3, 1],
];

fn mask(rng: &mut Pcg32, steps: usize, p_permille: u32, must: &[usize]) -> Vec<bool> {
    (0..steps).map(|i| must.contains(&i) || rng.below(1000) < p_permille).collect()
}

fn midi_hz(m: f64) -> f64 {
    440.0 * dmath::pow(2.0, (m - 69.0) / 12.0)
}

struct Buf {
    x: Vec<f64>,
}

impl Buf {
    fn osc(&mut self, t0: f64, freq: f64, amp: f64, decay: f64, length: f64, harmonics: usize) {
        let r = SR as f64;
        let s0 = (t0 * r) as i64;
        let n = (length * r) as i64;
        let k_env = dmath::exp(-1.0 / (decay * r));
        let att = (0.002 * r) as i64;
        let rel = (0.010 * r) as i64;
        for h in 1..=harmonics {
            let f = freq * h as f64;
            if f > r * 0.45 {
                break;
            }
            let w = TWO_PI * f / r;
            let (cw, sw) = (dmath::cos(w), dmath::sin(w));
            let (mut c, mut s) = (1.0f64, 0.0f64);
            let mut env = amp / h as f64;
            for i in 0..n {
                let j = s0 + i;
                if j >= self.x.len() as i64 {
                    break;
                }
                let g =
                    env * if i < att { i as f64 / att as f64 } else { 1.0 } * ((n - i) as f64 / rel as f64).min(1.0);
                if j >= 0 {
                    self.x[j as usize] += g * s;
                }
                let c2 = c * cw - s * sw;
                s = s * cw + c * sw;
                c = c2;
                env *= k_env;
            }
        }
    }

    fn noise(&mut self, t0: f64, amp: f64, decay: f64, length: f64, rng: &mut Pcg32, highpass: bool) {
        let r = SR as f64;
        let s0 = (t0 * r) as i64;
        let n = (length * r) as i64;
        let k_env = dmath::exp(-1.0 / (decay * r));
        let rel = (0.010 * r) as i64;
        let mut env = amp;
        let mut prev = 0.0;
        for i in 0..n {
            let j = s0 + i;
            if j >= self.x.len() as i64 {
                break;
            }
            let mut v = rng.next_u32() as f64 / 2_147_483_648.0 - 1.0;
            if highpass {
                let p = prev;
                prev = v;
                v -= p;
            }
            if j >= 0 {
                self.x[j as usize] += env * v * ((n - i) as f64 / rel as f64).min(1.0);
            }
            env *= k_env;
        }
    }
}

fn part(rng: &mut Pcg32, letter: char, steps: usize, used: &mut Vec<usize>, bookend: bool, chorus: bool) -> Part {
    // layout: intro/outro letters get one 4-bar phrase; others 2–4 phrases of 4 (mostly),
    // 8 or 6 bars
    // one phrase length per part: 4 bars, or 8 now and then; 2 to 4 phrases (intro and
    // outro: one); a 2-bar tag on the last 4-bar phrase now and then
    let layout = if bookend {
        vec![4]
    } else {
        let len = if rng.below(10) < 3 { 8 } else { 4 };
        let n = if len == 8 { 2 } else { 2 + rng.below(3) as usize };
        let mut l = vec![len; n];
        if len == 4 && rng.below(5) == 0 {
            *l.last_mut().unwrap() += 2;
        }
        l
    };
    // a fresh progression per part while any is left; past ten parts they repeat
    let mut pi = rng.below(PROGS.len() as u32) as usize;
    while used.len() < PROGS.len() && used.contains(&pi) {
        pi = (pi + 1) % PROGS.len();
    }
    used.push(pi);
    let half = steps / 2;
    let kick = mask(rng, steps, 250, &[0]);
    let snare = mask(rng, steps, 80, &if steps == 8 { vec![2, 6] } else { vec![half] });
    let hat = mask(rng, steps, if chorus { 950 } else { 450 }, &[]);
    let bass_steps = mask(rng, steps, 350, &[0]);
    let notes = 2 + rng.below(4) as usize;
    let mut motif: Vec<(usize, usize, i32)> = Vec::new();
    for _ in 0..notes {
        let st = rng.below(steps as u32) as usize;
        if motif.iter().any(|m| m.0 == st) {
            continue;
        }
        motif.push((st, rng.below(7) as usize, rng.below(2) as i32));
    }
    motif.sort();
    let _ = letter;
    Part {
        layout,
        kick,
        snare,
        hat,
        bass_steps,
        prog: PROGS[pi],
        motif,
        chord_harm: 1 + rng.below(4) as usize,
        lead_harm: 1 + rng.below(6) as usize,
        bass_harm: 2 + rng.below(6) as usize,
        level: if chorus { 1.0 } else { 0.55 + 0.3 * rng.below(1000) as f64 / 1000.0 },
        lead_decay: 0.05 + 0.25 * rng.below(1000) as f64 / 1000.0,
    }
}

/// One bar to synthesize: the part, where it sits in its phrase, and its transposition.
#[derive(Clone, Copy, Debug)]
struct BarEv {
    letter: char,
    /// Bar within its phrase, the phrase's length, and the phrase's index within its section.
    b: usize,
    len: usize,
    pi: usize,
    shift: i32,
}

/// Sound choices that a live version swaps (spec 14 sec 2.4 "timbre").
#[derive(Clone, Copy, Debug)]
struct Patch {
    kick_hz: f64,
    snare_hz: f64,
    hat_decay: f64,
    /// Added to every part's harmonic counts (at least 1 remains).
    harm: i32,
    chord_decay: f64,
}

const STUDIO: Patch = Patch { kick_hz: 52.0, snare_hz: 185.0, hat_decay: 0.012, harm: 0, chord_decay: 0.9 };

/// Beat times: the studio grid, or explicit times (seconds) for a live take.
enum Clock<'a> {
    Grid { lead_in: f64, beat_s: f64 },
    Times(&'a [f64]),
}

impl Clock<'_> {
    fn beat(&self, k: usize) -> f64 {
        match self {
            Clock::Grid { lead_in, beat_s } => lead_in + k as f64 * beat_s,
            Clock::Times(t) => t[k],
        }
    }
}

/// Everything drawn from the seed before synthesis.
struct Plan {
    meter: usize,
    steps: usize,
    bpm: f64,
    key: i32,
    lead_in: f64,
    parts: Vec<(char, Part)>,
    used: Vec<usize>,
    key_change: i32,
    /// Per section: letter, then phrases as lists of bar events.
    sections: Vec<(char, Vec<Vec<BarEv>>)>,
    transposed_section: Option<usize>,
}

fn plan(seed: u64, form: &str) -> Plan {
    let mut rng = Pcg32::new(seed, 0x5eed_5011);
    let meter = if rng.below(100) < 15 { 3 } else { 4 };
    let steps = meter * 2;
    let bpm = 92.0 + rng.below(49) as f64;
    let key = 40 + rng.below(12) as i32; // root of the bass octave, E2..D#3
    let letters: Vec<char> = form.chars().collect();
    // the chorus letter: 'C' when the form has I/V/C names, else the most frequent letter
    let named = letters.contains(&'V');
    let chorus_letter = if named {
        'C'
    } else {
        let mut best = letters[0];
        let mut bc = 0;
        for &c in &letters {
            let k = letters.iter().filter(|&&d| d == c).count();
            if k > bc {
                bc = k;
                best = c;
            }
        }
        best
    };
    let key_change = match rng.below(10) {
        0..=5 => 0,
        6..=7 => 1,
        _ => 2,
    };
    let last_chorus = letters.iter().rposition(|&c| c == chorus_letter);
    // part material, in order of first appearance
    let mut order: Vec<char> = Vec::new();
    for &c in &letters {
        if !order.contains(&c) {
            order.push(c);
        }
    }
    let mut used = Vec::new();
    let parts: Vec<(char, Part)> = order
        .iter()
        .map(|&c| {
            let bookend = named && (c == 'I' || c == 'O');
            (c, part(&mut rng, c, steps, &mut used, bookend, c == chorus_letter))
        })
        .collect();
    let lead_in = 0.5 + 0.25 * rng.below(4) as f64;
    let mut sections = Vec::new();
    let mut transposed_section = None;
    for (si, &c) in letters.iter().enumerate() {
        let p = &parts.iter().find(|q| q.0 == c).unwrap().1;
        let shift = if Some(si) == last_chorus { key_change } else { 0 };
        if shift != 0 {
            transposed_section = Some(si);
        }
        let phrases = p
            .layout
            .iter()
            .enumerate()
            .map(|(pi, &len)| (0..len).map(|b| BarEv { letter: c, b, len, pi, shift }).collect())
            .collect();
        sections.push((c, phrases));
    }
    Plan { meter, steps, bpm, key, lead_in, parts, used, key_change, sections, transposed_section }
}

/// Synthesize bar events on a clock into `buf`; `noise` drives every noise burst.
fn synth(pl: &Plan, bars: &[BarEv], clock: &Clock, patch: &Patch, buf: &mut Buf, noise: &mut Pcg32) {
    let get = |c: char| &pl.parts.iter().find(|p| p.0 == c).unwrap().1;
    let (meter, steps) = (pl.meter, pl.steps);
    let h = |n: usize| (n as i32 + patch.harm).max(1) as usize;
    for (bar, ev) in bars.iter().enumerate() {
        let p = get(ev.letter);
        let (b, len) = (ev.b, ev.len);
        let k0 = bar * meter;
        let bar_t = clock.beat(k0);
        let last = b + 1 == len;
        if b == 0 {
            let a = if ev.pi == 0 { 0.30 } else { 0.18 };
            buf.noise(bar_t, a, 0.5, 1.4, noise, true);
        }
        // chord for this bar: one per bar through the progression; the second half of an
        // 8-bar phrase ends on the tonic, and a tag repeats the last two chords
        let deg = if b >= 4 && len == 6 {
            p.prog[2 + (b - 4)]
        } else if len == 8 && b == 7 {
            0
        } else {
            p.prog[b % 4]
        };
        let shift = ev.shift;
        let key = pl.key;
        let root = key + shift + MAJOR[deg];
        let third = key + shift + MAJOR[(deg + 2) % 7] + if deg + 2 >= 7 { 12 } else { 0 };
        let fifth = key + shift + MAJOR[(deg + 4) % 7] + if deg + 4 >= 7 { 12 } else { 0 };
        // step times and lengths
        let (step_at, step_len, bar_len): (Vec<f64>, Vec<f64>, f64) = match clock {
            Clock::Grid { beat_s, .. } => {
                let step_s = beat_s / 2.0;
                ((0..steps).map(|st| bar_t + st as f64 * step_s).collect(), vec![step_s; steps], meter as f64 * beat_s)
            }
            Clock::Times(t) => {
                let mut at = Vec::with_capacity(steps);
                let mut ln = Vec::with_capacity(steps);
                for st in 0..steps {
                    let k = k0 + st / 2;
                    let d = (t[k + 1] - t[k]) / 2.0;
                    at.push(t[k] + (st % 2) as f64 * d);
                    ln.push(d);
                }
                (at, ln, t[k0 + meter] - bar_t)
            }
        };
        for &m in &[root + 24, third + 24, fifth + 24] {
            buf.osc(bar_t, midi_hz(m as f64), 0.10 * p.level, patch.chord_decay, bar_len, h(p.chord_harm));
        }
        for st in 0..steps {
            let t = step_at[st];
            let fill = last && st >= steps - 3;
            if p.kick[st] && !fill {
                buf.osc(t, patch.kick_hz, 0.8 * p.level, 0.08, 0.25, 3);
            }
            if p.snare[st] || fill {
                buf.noise(t, 0.30 * p.level, 0.05, 0.14, noise, false);
                buf.osc(t, patch.snare_hz, 0.15 * p.level, 0.04, 0.1, 1);
            }
            if p.hat[st] {
                buf.noise(t, 0.08, patch.hat_decay, 0.04, noise, true);
            }
            if p.bass_steps[st] {
                buf.osc(t, midi_hz(root as f64), 0.30 * p.level, 0.15, step_len[st] * 1.8, h(p.bass_harm));
            }
        }
        for &(st, d, o) in &p.motif {
            let m = key + shift + 36 + MAJOR[(d + deg) % 7] + 12 * o;
            buf.osc(step_at[st], midi_hz(m as f64), 0.16 * p.level, p.lead_decay, step_len[st] * 1.5, h(p.lead_harm));
        }
    }
}

fn normalize(x: &[f64]) -> Vec<f32> {
    let peak = x.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-9);
    x.iter().map(|v| (0.8 * v / peak) as f32).collect()
}

/// Re-letter `(start, n, letter)` sections by first appearance.
fn reletter(sections: Vec<(usize, usize, char)>) -> Vec<(usize, usize, String)> {
    let mut map: Vec<char> = Vec::new();
    sections
        .into_iter()
        .map(|(s, n, c)| {
            if !map.contains(&c) {
                map.push(c);
            }
            let i = map.iter().position(|&d| d == c).unwrap();
            (s, n, label_of(i))
        })
        .collect()
}

/// Render the song for `seed` and `form`.
pub fn render(seed: u64, form: &str) -> Song {
    let pl = plan(seed, form);
    let meter = pl.meter;
    let beat_s = 60.0 / pl.bpm;
    let bars: Vec<BarEv> = pl.sections.iter().flat_map(|s| s.1.iter().flatten().copied()).collect();
    let total_s = pl.lead_in + (bars.len() * meter) as f64 * beat_s + 2.0;
    let mut buf = Buf { x: vec![0.0; (total_s * SR as f64) as usize] };
    let mut noise = Pcg32::new(seed ^ 0x9e37_79b9, 7);
    let clock = Clock::Grid { lead_in: pl.lead_in, beat_s };
    synth(&pl, &bars, &clock, &STUDIO, &mut buf, &mut noise);

    let mut beats = Vec::new();
    let mut downbeats = Vec::new();
    let mut tbars = Vec::new();
    let mut phrases = Vec::new();
    let mut sections = Vec::new();
    let mut bar = 0usize;
    for (c, ph) in &pl.sections {
        sections.push((phrases.len(), ph.len(), *c));
        for p in ph {
            phrases.push((bar, p.len()));
            for _ in p {
                downbeats.push(beats.len());
                tbars.push((beats.len(), meter));
                for k in 0..meter {
                    beats.push(dmath::round_half_even(clock.beat(bar * meter + k) * SR as f64) as i64);
                }
                bar += 1;
            }
        }
    }
    Song {
        pcm: normalize(&buf.x),
        truth: Truth {
            seed,
            form: form.to_string(),
            bpm: pl.bpm,
            meter,
            beats,
            downbeats,
            bars: tbars,
            phrases,
            sections: reletter(sections),
            key_change: if pl.transposed_section.is_some() { pl.key_change } else { 0 },
            transposed_section: pl.transposed_section,
        },
    }
}

/// `A..Z`, then `AA, AB, …`.
pub fn label_of(i: usize) -> String {
    if i < 26 {
        ((b'A' + i as u8) as char).to_string()
    } else {
        let a = (i / 26 - 1).min(25);
        format!("{}{}", (b'A' + a as u8) as char, (b'A' + (i % 26) as u8) as char)
    }
}

/// The corpus: `n` songs cycling through `FORMS`, seeds from 1.
pub fn corpus(n: usize) -> Vec<(u64, &'static str)> {
    (0..n).map(|i| (i as u64 + 1, FORMS[i % FORMS.len()])).collect()
}

/// Test variants of a rendered song (tier 2.5 stand-ins that need no codec).
pub mod variants {
    use mpe_core::{dmath, Pcg32};

    /// Speed change by resampling (pitch moves too): `y[j] = x(j·speed)`, windowed sinc with
    /// 16 zero crossings. `speed` 1.02 plays 2 % faster.
    pub fn speed(x: &[f32], speed: f64) -> Vec<f32> {
        resample_ratio(x, speed)
    }

    /// Arbitrary-ratio resampling: output sample `j` reads input position `j·step`.
    pub fn resample_ratio(x: &[f32], step: f64) -> Vec<f32> {
        let zc = 16.0f64;
        let fc = (1.0 / step).min(1.0) * 0.95;
        let half = (zc / fc).ceil() as i64;
        let n_out = (x.len() as f64 / step) as usize;
        let mut y = Vec::with_capacity(n_out);
        for j in 0..n_out {
            let p = j as f64 * step;
            let c = dmath::floor(p) as i64;
            let mut acc = 0.0f64;
            for i in (c - half + 1)..=(c + half) {
                if i < 0 || i as usize >= x.len() {
                    continue;
                }
                let d = p - i as f64;
                let w = d * fc;
                let s =
                    if w == 0.0 { 1.0 } else { dmath::sin(core::f64::consts::PI * w) / (core::f64::consts::PI * w) };
                let u = d / half as f64;
                let win = if u.abs() >= 1.0 { 0.0 } else { 0.5 + 0.5 * dmath::cos(core::f64::consts::PI * u) };
                acc += x[i as usize] as f64 * fc * s * win;
            }
            y.push(acc as f32);
        }
        y
    }

    /// `n` zero samples in front (positive) or `-n` samples trimmed (negative).
    pub fn shift(x: &[f32], n: i64) -> Vec<f32> {
        if n >= 0 {
            let mut y = vec![0.0f32; n as usize];
            y.extend_from_slice(x);
            y
        } else {
            x[(-n as usize).min(x.len())..].to_vec()
        }
    }

    pub fn gain_db(x: &[f32], db: f64) -> Vec<f32> {
        let g = dmath::pow(10.0, db / 20.0) as f32;
        x.iter().map(|v| v * g).collect()
    }

    /// White noise at `snr_db` below the signal's RMS.
    pub fn noise(x: &[f32], snr_db: f64, seed: u64) -> Vec<f32> {
        let mut s = 0.0f64;
        for v in x {
            s += (*v as f64) * (*v as f64);
        }
        let rms = dmath::sqrt(s / x.len().max(1) as f64);
        let a = rms * dmath::pow(10.0, -snr_db / 20.0) * dmath::sqrt(3.0);
        let mut r = Pcg32::new(seed, 99);
        x.iter().map(|v| v + (a * (r.next_u32() as f64 / 2_147_483_648.0 - 1.0)) as f32).collect()
    }

    /// Through 44 100 or 48 000 Hz and back with the ingest resampler's input format: the
    /// returned signal is at `rate` and must be fed to `mpe_ingest`'s resampler.
    pub fn at_rate(x: &[f32], rate: u32) -> Vec<f32> {
        resample_ratio(x, 22_050.0 / rate as f64)
    }
}

/// Tier 2.4 (spec 14 sec 2.4): a synthetic "live version" of a tier-2.2 song, rendered from the
/// same plan with a recorded edit list, so the bar correspondence and label map are exact.
pub mod live {
    use super::*;

    /// Ground truth for a live variant. Bars, phrases and sections index the live take.
    #[derive(Debug, Clone)]
    pub struct LiveTruth {
        pub seed: u64,
        pub form: String,
        pub variant_seed: u64,
        pub meter: usize,
        pub tempo_factor: f64,
        pub transpose: i32,
        pub rt60: f64,
        pub crowd_db: f64,
        pub patch_swap: bool,
        /// The edits applied, in order, as short words (`repeat_phrase`, `drop_phrase`,
        /// `insert_solo`, `repeat_last_chorus`, `extend_outro`).
        pub edits: Vec<String>,
        /// Beat times in canonical samples (one past the last bar is not included).
        pub beats: Vec<i64>,
        pub downbeats: Vec<usize>,
        pub bars: Vec<(usize, usize)>,
        pub phrases: Vec<(usize, usize)>,
        /// `(start_phrase, phrases, live label)`, live labels re-lettered by first appearance.
        pub sections: Vec<(usize, usize, String)>,
        /// For every live bar, the studio bar it plays, or `None` for live-only material.
        pub bar_map: Vec<Option<usize>>,
        /// For every live section, the studio label it plays, or `None` (the solo).
        pub section_map: Vec<Option<String>>,
        /// Live label → studio label.
        pub label_map: Vec<(String, Option<String>)>,
        /// Where the music starts and ends (canonical samples), between the applause.
        pub music: (i64, i64),
    }

    impl LiveTruth {
        pub fn to_json(&self) -> Value {
            json!({
                "seed": self.seed, "form": self.form, "variant_seed": self.variant_seed,
                "meter": self.meter, "tempo_factor": self.tempo_factor, "transpose": self.transpose,
                "rt60": self.rt60, "crowd_db": self.crowd_db, "patch_swap": self.patch_swap,
                "edits": self.edits, "beats": self.beats, "downbeats": self.downbeats,
                "bars": self.bars.iter().map(|&(b, m)| json!({"start_beat": b, "meter": m})).collect::<Vec<_>>(),
                "phrases": self.phrases.iter().map(|&(s, n)| json!({"start_bar": s, "bars": n})).collect::<Vec<_>>(),
                "sections": self.sections.iter().map(|(s, n, l)| json!({"start_phrase": s, "phrases": n, "label": l})).collect::<Vec<_>>(),
                "bar_map": self.bar_map, "section_map": self.section_map,
                "label_map": self.label_map.iter().map(|(l, s)| json!({"live": l, "studio": s})).collect::<Vec<_>>(),
                "music": [self.music.0, self.music.1],
            })
        }
    }

    pub struct LiveSong {
        pub pcm: Vec<f32>,
        pub truth: LiveTruth,
    }

    fn uni(r: &mut Pcg32) -> f64 {
        r.next_u32() as f64 / 4_294_967_296.0
    }

    fn range(r: &mut Pcg32, a: f64, b: f64) -> f64 {
        a + (b - a) * uni(r)
    }

    /// Standard normal by Box–Muller with the deterministic helpers.
    fn gauss(r: &mut Pcg32) -> f64 {
        let u = (uni(r) + 1e-12).min(1.0);
        let v = uni(r);
        dmath::sqrt(-2.0 * dmath::ln(u)) * dmath::cos(TWO_PI * v)
    }

    type LBar = (BarEv, Option<usize>);
    type LSection = (char, Vec<Vec<LBar>>);

    /// Render the live variant `variant_seed` of the tier-2.2 song `(seed, form)`.
    pub fn live(seed: u64, form: &str, variant_seed: u64) -> LiveSong {
        let mut pl = plan(seed, form);
        let mut rng = Pcg32::new(seed ^ (variant_seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)), 0x11fe);
        let meter = pl.meter;

        // studio sections with their studio bar numbers
        let mut secs: Vec<LSection> = Vec::new();
        let mut sb = 0usize;
        for (c, ph) in &pl.sections {
            let phrases = ph
                .iter()
                .map(|p| {
                    p.iter()
                        .map(|&e| {
                            sb += 1;
                            (e, Some(sb - 1))
                        })
                        .collect()
                })
                .collect();
            secs.push((*c, phrases));
        }
        let studio_letters: Vec<char> = pl.sections.iter().map(|s| s.0).collect();
        let studio_label = |c: char| -> String {
            let mut seen: Vec<char> = Vec::new();
            for &d in &studio_letters {
                if !seen.contains(&d) {
                    seen.push(d);
                }
            }
            label_of(seen.iter().position(|&d| d == c).unwrap())
        };
        let named = studio_letters.contains(&'V');
        let chorus = pl.transposed_section.map(|i| studio_letters[i]).or_else(|| {
            if named {
                Some('C')
            } else {
                // most frequent letter, first on ties
                let mut best = (0, studio_letters[0]);
                for &c in &studio_letters {
                    let k = studio_letters.iter().filter(|&&d| d == c).count();
                    if k > best.0 {
                        best = (k, c);
                    }
                }
                Some(best.1)
            }
        });

        // edit list: each edit with probability one half, at least one
        let mut edits: Vec<String> = Vec::new();
        let mut pick: Vec<bool> = (0..5).map(|_| rng.below(2) == 0).collect();
        if !pick.iter().any(|&b| b) {
            pick[rng.below(5) as usize] = true;
        }
        // drop a phrase from a section that has two or more
        if pick[1] {
            let cand: Vec<usize> = (0..secs.len()).filter(|&i| secs[i].1.len() >= 2).collect();
            if !cand.is_empty() {
                let si = cand[rng.below(cand.len() as u32) as usize];
                let pi = rng.below(secs[si].1.len() as u32) as usize;
                secs[si].1.remove(pi);
                edits.push("drop_phrase".into());
            }
        }
        // repeat a phrase right after itself
        if pick[0] {
            let si = rng.below(secs.len() as u32) as usize;
            let pi = rng.below(secs[si].1.len() as u32) as usize;
            let p = secs[si].1[pi].clone();
            secs[si].1.insert(pi + 1, p);
            edits.push("repeat_phrase".into());
        }
        // repeat the last chorus
        if pick[3] {
            if let Some(ci) = chorus.and_then(|c| secs.iter().rposition(|s| s.0 == c)) {
                let s = secs[ci].clone();
                secs.insert(ci + 1, s);
                edits.push("repeat_last_chorus".into());
            }
        }
        // extend the outro: its last phrase once more
        if pick[4] {
            let last = secs.last_mut().unwrap();
            let p = last.1.last().unwrap().clone();
            last.1.push(p);
            edits.push("extend_outro".into());
        }
        // insert a 4–8-bar solo on new material after a section that is not the last
        let mut solo_letter = None;
        if pick[2] && secs.len() >= 2 {
            let letter = ('A'..='Z').rev().find(|c| !studio_letters.contains(c)).unwrap();
            let steps = pl.steps;
            let mut solo = part(&mut rng, letter, steps, &mut pl.used, false, false);
            let len = if rng.below(3) == 0 { 8 } else { 4 };
            solo.layout = vec![len];
            solo.level = 0.9;
            pl.parts.push((letter, solo));
            let after = rng.below(secs.len() as u32 - 1) as usize;
            let bars = (0..len).map(|b| (BarEv { letter, b, len, pi: 0, shift: 0 }, None)).collect();
            secs.insert(after + 1, (letter, vec![bars]));
            solo_letter = Some(letter);
            edits.push("insert_solo".into());
        }

        // transposition and timbre
        let transpose = [0, 0, 1, -1, 2, -2][rng.below(6) as usize];
        let patch_swap = rng.below(2) == 0;
        let patch = if patch_swap {
            Patch {
                kick_hz: range(&mut rng, 44.0, 64.0),
                snare_hz: range(&mut rng, 160.0, 230.0),
                hat_decay: range(&mut rng, 0.007, 0.02),
                harm: rng.below(3) as i32 - 1,
                chord_decay: range(&mut rng, 0.6, 1.2),
            }
        } else {
            STUDIO
        };

        // flatten
        let mut bars: Vec<BarEv> = Vec::new();
        let mut bar_map = Vec::new();
        let mut phrases = Vec::new();
        let mut sections = Vec::new();
        let mut section_map = Vec::new();
        for (c, ph) in &secs {
            sections.push((phrases.len(), ph.len(), *c));
            section_map.push(if Some(*c) == solo_letter { None } else { Some(studio_label(*c)) });
            for p in ph {
                phrases.push((bars.len(), p.len()));
                for &(mut e, m) in p {
                    e.shift += transpose;
                    bars.push(e);
                    bar_map.push(m);
                }
            }
        }
        let sections = reletter(sections);
        let mut label_map: Vec<(String, Option<String>)> = Vec::new();
        for (k, s) in sections.iter().enumerate() {
            if !label_map.iter().any(|l| l.0 == s.2) {
                label_map.push((s.2.clone(), section_map[k].clone()));
            }
        }

        // clock: tempo factor, a bounded random-walk drift and per-beat jitter
        let tempo_factor = range(&mut rng, 0.90, 1.10);
        let beat_s = 60.0 / (pl.bpm * tempo_factor);
        let pre = range(&mut rng, 2.0, 4.0);
        let nb = bars.len() * meter + 1;
        let mut nominal = Vec::with_capacity(nb);
        let mut t = pre + pl.lead_in;
        let mut d = 0.0f64;
        for _ in 0..nb {
            nominal.push(t);
            d = (d + 0.002 * gauss(&mut rng)).clamp(-0.03, 0.03);
            t += beat_s / (1.0 + d);
        }
        let mut times = Vec::with_capacity(nb);
        for k in 0..nb {
            let mut v = nominal[k] + 0.010 * gauss(&mut rng);
            if k > 0 {
                v = v.max(times[k - 1] + 0.5 * beat_s);
            }
            times.push(v);
        }

        let rt60 = range(&mut rng, 0.8, 2.5);
        let crowd_db = range(&mut rng, -30.0, -15.0);
        let post = range(&mut rng, 3.0, 5.0);
        let music_end = times[nb - 1];
        let total = music_end + 2.0 + post;
        let mut buf = Buf { x: vec![0.0; (total * SR as f64) as usize] };
        let mut noise = Pcg32::new(seed ^ 0x51ab_1e00 ^ variant_seed, 9);
        synth(&pl, &bars, &Clock::Times(&times), &patch, &mut buf, &mut noise);

        // room, then crowd
        let mut x = reverb(&buf.x, rt60, &mut rng);
        let rms = {
            let a = (pre * SR as f64) as usize;
            let b = ((music_end * SR as f64) as usize).min(x.len());
            let mut s = 0.0;
            for v in &x[a..b] {
                s += v * v;
            }
            dmath::sqrt(s / (b - a).max(1) as f64)
        };
        crowd(&mut x, rms * dmath::pow(10.0, crowd_db / 20.0), &mut rng);
        applause(&mut x, 0.3, pre - 0.3, rms * 0.5, &mut rng);
        applause(&mut x, music_end + 0.5, total - 0.2, rms * 0.6, &mut rng);

        let sr = SR as f64;
        let beats: Vec<i64> = times[..nb - 1].iter().map(|&t| dmath::round_half_even(t * sr) as i64).collect();
        let downbeats: Vec<usize> = (0..bars.len()).map(|b| b * meter).collect();
        let tbars: Vec<(usize, usize)> = (0..bars.len()).map(|b| (b * meter, meter)).collect();
        LiveSong {
            pcm: normalize(&x),
            truth: LiveTruth {
                seed,
                form: form.to_string(),
                variant_seed,
                meter,
                tempo_factor,
                transpose,
                rt60,
                crowd_db,
                patch_swap,
                edits,
                beats,
                downbeats,
                bars: tbars,
                phrases,
                sections,
                bar_map,
                section_map,
                label_map,
                music: (dmath::round_half_even(times[0] * sr) as i64, dmath::round_half_even(music_end * sr) as i64),
            },
        }
    }

    /// Convolution with a decaying-noise impulse response (−60 dB at `rt60`), mixed under the
    /// dry signal, by FFT overlap-add.
    fn reverb(x: &[f64], rt60: f64, rng: &mut Pcg32) -> Vec<f64> {
        let sr = SR as f64;
        let l = (rt60 * sr) as usize;
        let k = dmath::exp(-6.907_755_278_982_137 / (rt60 * sr)); // ln(1000)
        let mut ir = Vec::with_capacity(l);
        let mut g = 1.0;
        let mut e = 0.0;
        for i in 0..l {
            // a short pre-delay, then the tail
            let v = if i < (0.012 * sr) as usize { 0.0 } else { (2.0 * uni(rng) - 1.0) * g };
            e += v * v;
            ir.push(v);
            g *= k;
        }
        let norm = 1.0 / dmath::sqrt(e.max(1e-12));
        let wet = 0.45 * norm;
        let n = (2 * l).next_power_of_two().max(1024);
        let b = n - l + 1;
        let fft = Fft::new(n);
        let mut h: Vec<(f64, f64)> = (0..n).map(|i| (if i < l { ir[i] * wet } else { 0.0 }, 0.0)).collect();
        fft.run(&mut h, false);
        let mut y = x.to_vec();
        let mut at = 0;
        while at < x.len() {
            let m = b.min(x.len() - at);
            let mut s: Vec<(f64, f64)> = (0..n).map(|i| (if i < m { x[at + i] } else { 0.0 }, 0.0)).collect();
            fft.run(&mut s, false);
            for i in 0..n {
                let (a, c) = s[i];
                let (p, q) = h[i];
                s[i] = (a * p - c * q, a * q + c * p);
            }
            fft.run(&mut s, true);
            for (i, v) in s.iter().enumerate() {
                if at + i < y.len() {
                    y[at + i] += v.0 / n as f64;
                }
            }
            at += m;
        }
        y
    }

    /// A low, slowly breathing crowd bed: low-passed noise with a slow random gain.
    fn crowd(x: &mut [f64], level: f64, rng: &mut Pcg32) {
        let (mut lp, mut lp2, mut gain, mut target) = (0.0f64, 0.0f64, 1.0f64, 1.0f64);
        let a = 0.08;
        let mut s = 0.0;
        let mut buf = vec![0.0; x.len()];
        for (i, v) in buf.iter_mut().enumerate() {
            if i % 4410 == 0 {
                target = range(rng, 0.6, 1.4);
            }
            gain += (target - gain) * 0.0005;
            let w = 2.0 * uni(rng) - 1.0;
            lp += a * (w - lp);
            lp2 += a * (lp - lp2);
            *v = lp2 * gain;
            s += *v * *v;
        }
        let r = dmath::sqrt(s / buf.len().max(1) as f64).max(1e-12);
        for (o, v) in x.iter_mut().zip(buf) {
            *o += v * level / r;
        }
    }

    /// Applause between `t0` and `t1` seconds: dense short noise claps under a swell.
    fn applause(x: &mut [f64], t0: f64, t1: f64, level: f64, rng: &mut Pcg32) {
        let sr = SR as f64;
        let (a, b) = ((t0 * sr) as usize, ((t1 * sr) as usize).min(x.len()));
        if b <= a {
            return;
        }
        let len = (b - a) as f64;
        let claps = (len / sr * 120.0) as usize;
        for _ in 0..claps {
            let at = a + rng.below((b - a) as u32) as usize;
            let pos = (at - a) as f64 / len;
            let swell = (4.0 * pos).min(1.0) * (4.0 * (1.0 - pos)).min(1.0);
            let amp = level * swell * range(rng, 0.3, 1.0);
            let n = (range(rng, 0.004, 0.012) * sr) as usize;
            let k = dmath::exp(-5.0 / n as f64);
            let (mut g, mut prev) = (amp, 0.0);
            for j in 0..n {
                if at + j >= x.len() {
                    break;
                }
                let w = 2.0 * uni(rng) - 1.0;
                x[at + j] += g * (w - prev);
                prev = w;
                g *= k;
            }
        }
    }

    /// Iterative radix-2 complex FFT with twiddles from the deterministic helpers.
    struct Fft {
        n: usize,
        tw: Vec<(f64, f64)>,
    }

    impl Fft {
        fn new(n: usize) -> Fft {
            let tw = (0..n / 2)
                .map(|k| {
                    let a = -TWO_PI * k as f64 / n as f64;
                    (dmath::cos(a), dmath::sin(a))
                })
                .collect();
            Fft { n, tw }
        }
        /// In place; `inverse` conjugates the twiddles and leaves the result unscaled.
        fn run(&self, x: &mut [(f64, f64)], inverse: bool) {
            let n = self.n;
            let mut j = 0;
            for i in 1..n {
                let mut bit = n >> 1;
                while j & bit != 0 {
                    j ^= bit;
                    bit >>= 1;
                }
                j |= bit;
                if i < j {
                    x.swap(i, j);
                }
            }
            let mut len = 2;
            while len <= n {
                let step = n / len;
                for s in (0..n).step_by(len) {
                    for k in 0..len / 2 {
                        let (c, mut d) = self.tw[k * step];
                        if inverse {
                            d = -d;
                        }
                        let (ur, ui) = x[s + k];
                        let (vr, vi) = x[s + k + len / 2];
                        let (tr, ti) = (vr * c - vi * d, vr * d + vi * c);
                        x[s + k] = (ur + tr, ui + ti);
                        x[s + k + len / 2] = (ur - tr, ui - ti);
                    }
                }
                len <<= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// More distinct parts than chord progressions: the eleventh part used to search forever
    /// for an unused progression. Run on a thread so a regression fails instead of hanging.
    #[test]
    fn more_parts_than_progressions_terminates() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let song = render(1, "ABCDEFGHIJK");
            let _ = tx.send(song.truth.sections.len());
        });
        let sections =
            rx.recv_timeout(std::time::Duration::from_secs(120)).expect("render of an 11-part form did not finish");
        assert_eq!(sections, 11);
    }
}
