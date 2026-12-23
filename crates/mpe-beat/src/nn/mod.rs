//! Neural tier (05 sec 7): a port of the Beat This model for inference, its log-mel front
//! end, the weights container and the post-processing that turns frame logits into beats.

pub mod mel;
pub mod model;
pub mod weights;

pub use model::BeatThis;
pub use weights::{load_verified, Weights, PINNED_SHA256};

use mpe_core::dmath;

/// Frame logits for a song (mono, 22 050 Hz).
pub struct Activations {
    pub beat: Vec<f32>,
    pub downbeat: Vec<f32>,
}

pub fn activations(model: &BeatThis, pcm: &[f32]) -> Activations {
    let (n, spect) = mel::log_mel(pcm);
    let (beat, downbeat) = model::predict(model, &spect, n);
    Activations { beat, downbeat }
}

/// Peak picking (05 sec 7): a frame whose logit is at least 0 (activation ≥ 0.5) and the
/// largest within ±3 frames; on equal values the earliest frame wins.
pub fn peaks(l: &[f32]) -> Vec<usize> {
    let n = l.len();
    let mut out = Vec::new();
    for t in 0..n {
        let v = l[t];
        if v < 0.0 {
            continue;
        }
        let lo = t.saturating_sub(3);
        let hi = (t + 3).min(n - 1);
        let mut ok = true;
        for (j, &w) in l.iter().enumerate().take(hi + 1).skip(lo) {
            if w > v || (w == v && j < t) {
                ok = false;
                break;
            }
        }
        if ok {
            out.push(t);
        }
    }
    out
}

/// Sub-frame time in samples by a parabola through the peak and its neighbours.
pub fn refine(l: &[f32], t: usize) -> f64 {
    let hop = mel::HOP as f64;
    if t == 0 || t + 1 >= l.len() {
        return t as f64 * hop;
    }
    let (a, b, c) = (l[t - 1] as f64, l[t] as f64, l[t + 1] as f64);
    let den = a - 2.0 * b + c;
    let d = if den < 0.0 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
    (t as f64 + d) * hop
}

/// Beats in samples, their confidences in permille and a per-beat downbeat feature for the
/// meter decoder (the downbeat activation near the beat).
pub struct NnBeats {
    pub beats: Vec<i64>,
    pub confidence: Vec<u16>,
    pub downbeat_feature: Vec<f64>,
}

pub fn beats_from(act: &Activations) -> NnBeats {
    let pk = peaks(&act.beat);
    let raw: Vec<f64> = pk.iter().map(|&t| refine(&act.beat, t)).collect();
    let beats = crate::track::regularize(&raw);
    let confidence =
        pk.iter().map(|&t| dmath::round_half_even(model::sigmoid(act.beat[t]) as f64 * 1000.0) as u16).collect();
    let n = act.downbeat.len();
    let downbeat_feature = beats
        .iter()
        .map(|&s| {
            if n == 0 {
                return 0.0;
            }
            let f = (dmath::round_half_even(s as f64 / mel::HOP as f64) as usize).min(n - 1);
            let mut m = f32::NEG_INFINITY;
            for &v in &act.downbeat[f.saturating_sub(1)..=(f + 1).min(n - 1)] {
                m = m.max(v);
            }
            model::sigmoid(m) as f64
        })
        .collect();
    NnBeats { beats, confidence, downbeat_feature }
}
