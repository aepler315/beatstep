//! Scoring against tier-2.2 truth (spec 15 STR-02..05).
#![allow(dead_code)]

use mpe_beat::{analyze_beats, BeatParams};
use mpe_ingest::CanonicalAudio;
use mpe_songgen::{render, Truth};
use serde_json::Value;

pub struct Run {
    pub truth: Truth,
    pub total: i64,
    pub beats: Value,
    pub st: Value,
}

/// End to end: the beat tracker's beats and downbeats.
pub fn run(seed: u64, form: &str) -> Run {
    let song = render(seed, form);
    let total = song.pcm.len() as i64;
    let a = CanonicalAudio { pcm: song.pcm, file_sha256: format!("sha256:{:064x}", seed) };
    let beats = analyze_beats(&a, &BeatParams::default()).value.expect("beats").artifact;
    let st = mpe_structure::analyze_structure(&a, &beats, &[]).value.expect("structure");
    Run { truth: song.truth, total, beats, st }
}

pub use mpe_structure::selftest::oracle_beats;

/// Structure on oracle beats.
pub fn run_oracle(seed: u64, form: &str) -> Run {
    let song = render(seed, form);
    let total = song.pcm.len() as i64;
    let beats = oracle_beats(&song.pcm, &song.truth);
    let a = CanonicalAudio { pcm: song.pcm, file_sha256: format!("sha256:{:064x}", seed) };
    let st = mpe_structure::analyze_structure(&a, &beats, &[]).value.expect("structure");
    Run { truth: song.truth, total, beats, st }
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

/// Boundary hits with tolerance `tol` samples (greedy one-to-one matching):
/// `(hits, estimated, reference)`.
pub fn f_measure(est: &[i64], refb: &[i64], tol: i64) -> (usize, usize, usize) {
    let mut used = vec![false; est.len()];
    let mut hit = 0;
    for &r in refb {
        let mut best: Option<(i64, usize)> = None;
        for (i, &e) in est.iter().enumerate() {
            let d = (e - r).abs();
            if !used[i] && d <= tol && best.is_none_or(|b| d < b.0) {
                best = Some((d, i));
            }
        }
        if let Some((_, i)) = best {
            used[i] = true;
            hit += 1;
        }
    }
    (hit, est.len(), refb.len())
}

pub fn f_of(c: (usize, usize, usize)) -> f64 {
    let (h, e, r) = c;
    if e + r == 0 {
        return 1.0;
    }
    2.0 * h as f64 / (e + r) as f64
}

/// Estimated bar, phrase and section start samples.
pub fn est_bounds(r: &Run) -> (Vec<i64>, Vec<i64>, Vec<i64>) {
    let beats = ints(&r.beats["beats"]);
    let bars: Vec<usize> =
        r.st["bars"].as_array().unwrap().iter().map(|b| b["start_beat"].as_u64().unwrap() as usize).collect();
    let bar_t: Vec<i64> = bars.iter().map(|&b| beats[b]).collect();
    let ph: Vec<usize> =
        r.st["phrases"].as_array().unwrap().iter().map(|p| p["start_bar"].as_u64().unwrap() as usize).collect();
    let ph_t: Vec<i64> = ph.iter().map(|&b| bar_t[b]).collect();
    let se_t: Vec<i64> = r.st["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| ph_t[s["start_phrase"].as_u64().unwrap() as usize])
        .collect();
    (bar_t, ph_t, se_t)
}

pub fn ref_bounds(t: &Truth) -> (Vec<i64>, Vec<i64>, Vec<i64>) {
    let bar_t: Vec<i64> = t.bars.iter().map(|&(b, _)| t.beats[b]).collect();
    let ph_t: Vec<i64> = t.phrases.iter().map(|&(b, _)| bar_t[b]).collect();
    let se_t: Vec<i64> = t.sections.iter().map(|s| ph_t[s.0]).collect();
    (bar_t, ph_t, se_t)
}

/// Estimated label of every truth bar (the section covering the bar's midpoint) beside the
/// truth label.
pub fn bar_labels(r: &Run) -> (Vec<String>, Vec<String>) {
    let t = &r.truth;
    let (bar_t, _, _) = ref_bounds(t);
    let mut ref_names = Vec::new();
    for s in &t.sections {
        let bars: usize = t.phrases[s.0..s.0 + s.1].iter().map(|p| p.1).sum();
        for _ in 0..bars {
            ref_names.push(s.2.clone());
        }
    }
    let (_, _, se_t) = est_bounds(r);
    let est_names: Vec<String> =
        r.st["sections"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap().to_string()).collect();
    let est: Vec<String> = (0..bar_t.len())
        .map(|k| {
            let mid = (bar_t[k] + bar_t.get(k + 1).copied().unwrap_or(r.total)) / 2;
            est_names[se_t.iter().rposition(|&s| s <= mid).unwrap_or(0)].clone()
        })
        .collect();
    (ref_names, est)
}

/// Pairwise label F over truth bars.
pub fn pairwise(r: &Run) -> f64 {
    let (rl, el) = bar_labels(r);
    let n = el.len();
    let (mut both, mut e_pairs, mut r_pairs) = (0u64, 0u64, 0u64);
    for i in 0..n {
        for j in i + 1..n {
            let rs = rl[i] == rl[j];
            let es = el[i] == el[j];
            r_pairs += rs as u64;
            e_pairs += es as u64;
            both += (rs && es) as u64;
        }
    }
    let p = if e_pairs == 0 { 1.0 } else { both as f64 / e_pairs as f64 };
    let rc = if r_pairs == 0 { 1.0 } else { both as f64 / r_pairs as f64 };
    if p + rc == 0.0 {
        0.0
    } else {
        2.0 * p * rc / (p + rc)
    }
}

/// Totals over a corpus: (bar, phrase, section) hit counts and the label F per song.
#[derive(Default)]
pub struct Totals {
    pub bars: (usize, usize, usize),
    pub phrases: (usize, usize, usize),
    pub sections: (usize, usize, usize),
    pub labels: Vec<f64>,
    /// Phrase hits with each 8-bar truth phrase read as two 4-bar phrases.
    pub phrases4: (usize, usize, usize),
    pub key_change_ok: (usize, usize),
}

fn add(a: &mut (usize, usize, usize), b: (usize, usize, usize)) {
    a.0 += b.0;
    a.1 += b.1;
    a.2 += b.2;
}

/// Score one run into the totals; returns a one-line summary.
pub fn score(r: &Run, t: &mut Totals) -> String {
    let half = 11_025;
    let (eb, ep, es) = est_bounds(r);
    let (rb, rp, rs) = ref_bounds(&r.truth);
    let tol_bar = (60.0 / r.truth.bpm * 22050.0 / 2.0) as i64;
    let fb = f_measure(&eb, &rb, tol_bar);
    let fp = f_measure(&ep, &rp, half);
    let fs = f_measure(&es, &rs, half);
    let f = pairwise(r);
    let t4 = &r.truth;
    let mut rp4 = Vec::new();
    for &(b, l) in &t4.phrases {
        rp4.push(t4.beats[t4.bars[b].0]);
        if l == 8 {
            rp4.push(t4.beats[t4.bars[b + 4].0]);
        }
    }
    add(&mut t.phrases4, f_measure(&ep, &rp4, half));
    add(&mut t.bars, fb);
    add(&mut t.phrases, fp);
    add(&mut t.sections, fs);
    t.labels.push(f);
    if let Some(ts) = r.truth.transposed_section {
        // the transposed chorus must carry the label of the chorus's earlier occurrences
        let (rl, el) = bar_labels(r);
        let lab = &r.truth.sections[ts].2;
        // scored by majority over the section's bars, so a boundary error (STR-04's job)
        // does not count twice
        let (sp, np) = (r.truth.sections[ts].0, r.truth.sections[ts].1);
        let b0 = r.truth.phrases[sp].0;
        let b1 = r.truth.phrases[sp + np - 1].0 + r.truth.phrases[sp + np - 1].1;
        let earlier: Vec<usize> = (0..b0).filter(|&b| &rl[b] == lab).collect();
        let mut votes: std::collections::BTreeMap<&String, usize> = Default::default();
        for b in &earlier {
            *votes.entry(&el[*b]).or_default() += 1;
        }
        let chorus = votes.iter().max_by_key(|(k, v)| (**v, std::cmp::Reverse(*k))).map(|(k, _)| (*k).clone());
        let hits = (b0..b1).filter(|&b| Some(&el[b]) == chorus.as_ref()).count();
        t.key_change_ok.1 += 1;
        if 2 * hits > b1 - b0 {
            t.key_change_ok.0 += 1;
        }
    }
    format!(
        "seed {:3} {:10} m{} {:.0}bpm kc{} | bars {:.3} ({}/{}) phr {:.3} sec {:.3} lab {:.3}",
        r.truth.seed,
        r.truth.form,
        r.truth.meter,
        r.truth.bpm,
        r.truth.key_change,
        f_of(fb),
        eb.len(),
        rb.len(),
        f_of(fp),
        f_of(fs),
        f
    )
}

pub fn detail(r: &Run) -> String {
    let tp: Vec<usize> = r.truth.phrases.iter().map(|p| p.1).collect();
    let epl: Vec<u64> = r.st["phrases"].as_array().unwrap().iter().map(|p| p["bars"].as_u64().unwrap()).collect();
    let ts: Vec<String> = r.truth.sections.iter().map(|s| format!("{}{}", s.2, s.1)).collect();
    let est: Vec<String> = r.st["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| format!("{}{}", s["label"].as_str().unwrap(), s["phrases"]))
        .collect();
    format!("   truth phrases {tp:?}\n   est   phrases {epl:?}\n   truth sections {ts:?}\n   est   sections {est:?}")
}
