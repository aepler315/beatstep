//! Synthetic beat and structure artifacts for tests, sweeps and benchmarks (14 sec 5.7). Real
//! songs come from the analysis modules; these only give the generator varied input.

use mpe_core::Pcg32;
use serde_json::{json, Value};

/// A synthetic beat artifact: `n` beats at `bpm`, 4/4, intensity pattern from `seed`.
pub fn synth_beats(bpm: i64, n: usize, seed: u64, free: &[(usize, usize)]) -> Value {
    let period = 22050 * 60 / bpm;
    let beats: Vec<i64> = (0..n as i64).map(|i| i * period + 4410).collect();
    let mut rng = Pcg32::new(seed, 7);
    let intensity: Vec<i64> = (0..n).map(|i| if i % 4 == 0 { 900 } else { 300 + rng.below(500) as i64 }).collect();
    let onsets: Vec<Value> = beats
        .iter()
        .zip(&intensity)
        .flat_map(|(&b, &v)| {
            let mut o = vec![json!([b, v])];
            if rng.below(3) == 0 {
                o.push(json!([b + period / 2, 200 + rng.below(700) as i64]));
            }
            o
        })
        .collect();
    let free_regions: Vec<Value> = free.iter().map(|&(a, b)| json!([beats[a], beats[b]])).collect();
    json!({
        "schema": "mpe.beats/1",
        "audio": {"canonical_frames": beats[n - 1] + period * 2},
        "beats": beats,
        "beat_intensity": intensity,
        "downbeats": (0..n).step_by(4).collect::<Vec<_>>(),
        "onsets": onsets,
        "free_regions": free_regions,
        "id": format!("sha256:{:064x}", seed),
    })
}

/// A synthetic structure over `n` beats: 4/4 bars, 4-bar phrases, sections from `labels`
/// (one label per section, `phrases_per` phrases each). `free` marks free-play sections.
pub fn synth_structure(n: usize, labels: &str, phrases_per: usize, free: &[usize]) -> Value {
    let bars: Vec<Value> = (0..n / 4).map(|b| json!({"start_beat": b * 4, "meter": 4})).collect();
    let nph = bars.len() / 4;
    let phrases: Vec<Value> = (0..nph).map(|p| json!({"start_bar": p * 4, "bars": 4})).collect();
    let mut seen: Vec<char> = Vec::new();
    let mut sections = Vec::new();
    for (i, ch) in labels.chars().enumerate() {
        let sp = i * phrases_per;
        if sp >= nph {
            break;
        }
        let li = seen.iter().position(|&c| c == ch).unwrap_or_else(|| {
            seen.push(ch);
            seen.len() - 1
        });
        let rep = labels.chars().take(i).filter(|&c| c == ch).count();
        let inten = [420, 780, 600, 900][li % 4];
        sections.push(json!({
            "label": ch.to_string(), "label_index": li, "repeat_index": rep,
            "intensity": inten, "start_phrase": sp,
            "phrases": phrases_per.min(nph - sp), "free_play": free.contains(&i),
        }));
    }
    json!({"schema": "mpe.structure/1", "bars": bars, "phrases": phrases, "sections": sections,
        "id": format!("sha256:{:064x}", n as u64 * 31 + labels.len() as u64)})
}
