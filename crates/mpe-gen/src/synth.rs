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

/// A stand-in structure for a real song until structure analysis lands (M6, spec 06): bars
/// from the beat artifact's downbeats, 4-bar phrases, 2-phrase sections labelled A B A B C B
/// in turn, each with the mean beat intensity of its beats.
pub fn structure_from_beats(b: &Value) -> Value {
    let ints = |v: &Value| -> Vec<i64> {
        v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
    };
    let n = ints(&b["beats"]).len();
    // Checked as the full integer: narrowing first would wrap 2^32 + 1 to beat 1 on wasm32 only.
    let mut downs: Vec<usize> =
        ints(&b["downbeats"]).into_iter().filter_map(|d| usize::try_from(d).ok().filter(|&d| d < n)).collect();
    downs.sort();
    downs.dedup();
    if downs.is_empty() {
        downs = (0..n).step_by(4).collect();
    }
    let bars: Vec<Value> = downs
        .iter()
        .enumerate()
        .map(|(i, &d)| {
            let m = downs.get(i + 1).map(|&e| e - d).unwrap_or(4).clamp(1, 16);
            json!({"start_beat": d, "meter": m})
        })
        .collect();
    let nph = bars.len().div_ceil(4);
    let phrases: Vec<Value> =
        (0..nph).map(|p| json!({"start_bar": p * 4, "bars": 4.min(bars.len() - p * 4)})).collect();
    let inten = ints(&b["beat_intensity"]);
    let mean = |from: usize, to: usize| -> i64 {
        let s: Vec<i64> = inten.iter().skip(from).take(to.saturating_sub(from)).copied().collect();
        if s.is_empty() {
            500
        } else {
            (s.iter().sum::<i64>() / s.len() as i64).clamp(0, 1000)
        }
    };
    let labels = ['A', 'B', 'A', 'B', 'C', 'B'];
    let mut sections = Vec::new();
    let mut sp = 0;
    let mut i = 0;
    while sp < nph {
        let np = 2.min(nph - sp);
        let ch = labels[i % labels.len()];
        let li = match ch {
            'A' => 0,
            'B' => 1,
            _ => 2,
        };
        let from = downs.get(sp * 4).copied().unwrap_or(n);
        let to = downs.get((sp + np) * 4).copied().unwrap_or(n);
        let rep = labels.iter().cycle().take(i).filter(|&&c| c == ch).count();
        sections.push(json!({
            "label": ch.to_string(), "label_index": li, "repeat_index": rep,
            "intensity": mean(from, to), "start_phrase": sp, "phrases": np, "free_play": false,
        }));
        sp += np;
        i += 1;
    }
    let mut v =
        json!({"schema": "mpe.structure/1", "bars": bars, "phrases": phrases, "sections": sections, "stand_in": true});
    let id = mpe_core::content_id(&v).unwrap_or_default();
    v["id"] = id.into();
    v
}
