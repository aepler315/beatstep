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

/// Render the song for `seed` and `form`.
pub fn render(seed: u64, form: &str) -> Song {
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
    let get = |c: char| &parts.iter().find(|p| p.0 == c).unwrap().1;

    // timeline
    let beat_s = 60.0 / bpm;
    let lead_in = 0.5 + 0.25 * rng.below(4) as f64;
    let total_bars: usize = letters.iter().map(|&c| get(c).layout.iter().sum::<usize>()).sum();
    let total_s = lead_in + (total_bars * meter) as f64 * beat_s + 2.0;
    let mut buf = Buf { x: vec![0.0; (total_s * SR as f64) as usize] };
    let mut noise = Pcg32::new(seed ^ 0x9e37_79b9, 7);

    let mut beats = Vec::new();
    let mut downbeats = Vec::new();
    let mut bars = Vec::new();
    let mut phrases = Vec::new();
    let mut sections = Vec::new();
    let mut transposed_section = None;
    let mut bar = 0usize;
    for (si, &c) in letters.iter().enumerate() {
        let p = get(c);
        let shift = if Some(si) == last_chorus { key_change } else { 0 };
        if shift != 0 {
            transposed_section = Some(si);
        }
        sections.push((phrases.len(), p.layout.len(), c));
        for (pi, &len) in p.layout.iter().enumerate() {
            phrases.push((bar, len));
            for b in 0..len {
                let bar_t = lead_in + (bar * meter) as f64 * beat_s;
                downbeats.push(beats.len());
                bars.push((beats.len(), meter));
                for k in 0..meter {
                    beats.push(dmath::round_half_even((bar_t + k as f64 * beat_s) * SR as f64) as i64);
                }
                let last = b + 1 == len;
                if b == 0 {
                    let a = if pi == 0 { 0.30 } else { 0.18 };
                    buf.noise(bar_t, a, 0.5, 1.4, &mut noise, true);
                }
                // chord for this bar: one per bar through the progression; the second half of
                // an 8-bar phrase ends on the tonic, and a tag repeats the last two chords
                let deg = if b >= 4 && len == 6 {
                    p.prog[2 + (b - 4)]
                } else if len == 8 && b == 7 {
                    0
                } else {
                    p.prog[b % 4]
                };
                let root = key + shift + MAJOR[deg];
                let third = key + shift + MAJOR[(deg + 2) % 7] + if deg + 2 >= 7 { 12 } else { 0 };
                let fifth = key + shift + MAJOR[(deg + 4) % 7] + if deg + 4 >= 7 { 12 } else { 0 };
                let step_s = beat_s / 2.0;
                for &m in &[root + 24, third + 24, fifth + 24] {
                    buf.osc(bar_t, midi_hz(m as f64), 0.10 * p.level, 0.9, meter as f64 * beat_s, p.chord_harm);
                }
                for st in 0..steps {
                    let t = bar_t + st as f64 * step_s;
                    let fill = last && st >= steps - 3;
                    if p.kick[st] && !fill {
                        buf.osc(t, 52.0, 0.8 * p.level, 0.08, 0.25, 3);
                    }
                    if p.snare[st] || fill {
                        buf.noise(t, 0.30 * p.level, 0.05, 0.14, &mut noise, false);
                        buf.osc(t, 185.0, 0.15 * p.level, 0.04, 0.1, 1);
                    }
                    if p.hat[st] {
                        buf.noise(t, 0.08, 0.012, 0.04, &mut noise, true);
                    }
                    if p.bass_steps[st] {
                        buf.osc(t, midi_hz(root as f64), 0.30 * p.level, 0.15, step_s * 1.8, p.bass_harm);
                    }
                }
                for &(st, d, o) in &p.motif {
                    let m = key + shift + 36 + MAJOR[(d + deg) % 7] + 12 * o;
                    buf.osc(
                        bar_t + st as f64 * step_s,
                        midi_hz(m as f64),
                        0.16 * p.level,
                        p.lead_decay,
                        step_s * 1.5,
                        p.lead_harm,
                    );
                }
                bar += 1;
            }
        }
    }
    let peak = buf.x.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-9);
    let pcm: Vec<f32> = buf.x.iter().map(|v| (0.8 * v / peak) as f32).collect();

    // re-letter by first appearance
    let mut map: Vec<char> = Vec::new();
    let sections = sections
        .into_iter()
        .map(|(s, n, c)| {
            if !map.contains(&c) {
                map.push(c);
            }
            let i = map.iter().position(|&d| d == c).unwrap();
            (s, n, label_of(i))
        })
        .collect();
    Song {
        pcm,
        truth: Truth {
            seed,
            form: form.to_string(),
            bpm,
            meter,
            beats,
            downbeats,
            bars,
            phrases,
            sections,
            key_change: if transposed_section.is_some() { key_change } else { 0 },
            transposed_section,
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
