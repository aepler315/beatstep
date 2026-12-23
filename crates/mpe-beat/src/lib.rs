//! `mpe-beat`: classic beat analysis (spec 05 sec 3–9) and analysis overrides (sec 10).

pub mod fft;
pub mod frontend;
pub mod meter;
pub mod nn;
pub mod overrides;
pub mod selftest;
pub mod tempo;
pub mod track;

use mpe_core::{dmath, quantize, round_div, Diag, Diagnostics, Outcome, HOP, SR};
use mpe_ingest::CanonicalAudio;
use serde_json::{json, Value};

pub const BEAT_VERSION: &str = "mpe-beat/1.0.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Classic,
    Neural,
}

#[derive(Debug, Clone, Copy)]
pub struct BeatParams {
    pub tier: Tier,
}

impl Default for BeatParams {
    fn default() -> Self {
        BeatParams { tier: Tier::Classic }
    }
}

impl BeatParams {
    pub fn to_json(&self) -> Value {
        json!({ "schema": "mpe.beat-params/1", "tier": match self.tier { Tier::Classic => "classic", Tier::Neural => "neural" } })
    }
}

/// `round_div(60 000 · SR, round_half_even(P_samples))`, clamped to the schema range.
pub fn bpm_milli(period_frames: f64) -> i64 {
    let ps = dmath::round_half_even(period_frames * HOP as f64).max(1.0) as i128;
    (round_div(60_000 * SR as i128, ps) as i64).clamp(20_000, 400_000)
}

/// Intensity (05 sec 9): RMS dB per beat span smoothed over a bar, onset density, rank
/// percentile of `0.7 z(rms_db) + 0.3 z(dens)` in permille (ties by index).
pub fn intensity(pcm: &[f32], beats: &[i64], onsets: &[i64], meter: &[usize]) -> Vec<u16> {
    let n = beats.len();
    if n == 0 {
        return vec![];
    }
    let total = pcm.len() as i64;
    let mut rms = Vec::with_capacity(n);
    let mut dens = Vec::with_capacity(n);
    for i in 0..n {
        let a = beats[i].clamp(0, total);
        let b = if i + 1 < n { beats[i + 1] } else { total }.clamp(a, total);
        let mut s = 0.0f64;
        for &v in &pcm[a as usize..b as usize] {
            s += v as f64 * v as f64;
        }
        let mean = if b > a { s / (b - a) as f64 } else { 0.0 };
        rms.push(10.0 * dmath::log10(mean + 1e-10));
        dens.push(onsets.iter().filter(|&&o| o >= a && o < b).count() as f64);
    }
    let smooth: Vec<f64> = (0..n)
        .map(|i| {
            let m = meter.get(i).copied().unwrap_or(4).max(1);
            let lo = i.saturating_sub((m - 1) / 2);
            let hi = (i + m / 2).min(n - 1);
            let mut s = 0.0;
            for v in &rms[lo..=hi] {
                s += v;
            }
            s / (hi - lo + 1) as f64
        })
        .collect();
    let (zr, zd) = (meter::zscore(&smooth), meter::zscore(&dens));
    let raw: Vec<f64> = (0..n).map(|i| 0.7 * zr[i] + 0.3 * zd[i]).collect();
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| raw[a].total_cmp(&raw[b]).then(a.cmp(&b)));
    let mut out = vec![0u16; n];
    for (rank, &i) in idx.iter().enumerate() {
        out[i] = if n == 1 { 500 } else { round_div(1000 * rank as i128, (n - 1) as i128) as u16 };
    }
    out
}

/// Intermediate results, kept for tests and the bench page.
pub struct Analysis {
    pub artifact: Value,
    pub period_frames: f64,
    pub tuning_cents: f64,
}

struct Tracked {
    kept: Vec<usize>,
    flux_frames: Vec<usize>,
    beats: Vec<i64>,
    dropped: Vec<(i64, i64)>,
}

/// 05 sec 6.1–6.3 with our additions: music end, silent-run removal, onset snap.
fn track_beats(o: &[f32], pcm: &[f32], local: &[f64], period: f64) -> Tracked {
    let frames = track::dp_track(o, local);
    let frames: Vec<usize> = match track::music_start(o) {
        Some(s) => frames.into_iter().filter(|&t| t + 2 >= s).collect(),
        None => vec![],
    };
    let frames: Vec<usize> = match track::music_end(o) {
        Some(e) => frames.into_iter().filter(|&t| t <= e + 2).collect(),
        None => vec![],
    };
    let keep = track::drop_silent_runs(o, &frames, period);
    // Kept-beat indices that follow a dropped silent run become free-region spans.
    let mut after_drop: Vec<usize> = Vec::new();
    let mut kept: Vec<usize> = Vec::new();
    let mut pending = false;
    for (&t, &k) in frames.iter().zip(&keep) {
        if k {
            if pending && !kept.is_empty() {
                after_drop.push(kept.len());
            }
            pending = false;
            kept.push(t);
        } else {
            pending = true;
        }
    }
    let refined: Vec<(f64, usize)> = kept.iter().map(|&t| track::refine(o, t)).collect();
    let flux_frames = refined.iter().map(|x| x.1).collect();
    let raw: Vec<f64> = refined.iter().map(|x| track::snap(pcm, x.0)).collect();
    let beats = track::regularize(&raw);
    let dropped = after_drop.iter().map(|&k| (beats[k - 1], beats[k])).collect();
    Tracked { kept, flux_frames, beats, dropped }
}

pub fn analyze_beats(a: &CanonicalAudio, p: &BeatParams) -> Outcome<Analysis> {
    analyze_beats_with(a, p, None)
}

/// As `analyze_beats`, with the neural tier's model when it is loaded (05 sec 7). Asking for
/// the neural tier without a model falls back to classic with `BEAT_NN_UNAVAILABLE`.
pub fn analyze_beats_with(a: &CanonicalAudio, p: &BeatParams, model: Option<&nn::BeatThis>) -> Outcome<Analysis> {
    let mut diags = Diagnostics::new();
    let mut model = if p.tier == Tier::Neural { model } else { None };
    if p.tier == Tier::Neural && model.is_none() {
        diags.push(Diag::info(
            "BEAT_NN_UNAVAILABLE",
            "Better beat detection isn't available, so the standard detector was used.",
        ));
    }
    let f = frontend::analyze(&a.pcm);
    let o = &f.onset;
    let onsets = track::pick_onsets(o);
    let tempo = tempo::estimate(o);

    let mut tempo = tempo;
    let mut beats: Vec<i64> = Vec::new();
    let mut conf: Vec<u16> = Vec::new();
    let mut dropped: Vec<(i64, i64)> = Vec::new();
    let mut flux_frames: Vec<usize> = Vec::new();
    // 05 sec 2.5: a silent file (peak below -90 dBFS, `ING_SILENT`) gets no beats, so the whole
    // file becomes a free region. The onset envelope is self-normalized, so check the absolute peak.
    // The neural tier is skipped too, so both tiers give the same free play.
    let silent = mpe_ingest::is_silent(&a.pcm);
    let mut nn_feat: Option<Vec<f64>> = None;
    // Finite weights can still overflow on some audio. Logits that are not all finite would pass
    // peak picking as a dense grid, so the classic result is used instead (SPEC-NOTES 100e).
    let act = model.filter(|_| !silent).map(|m| nn::activations(m, &a.pcm));
    let act = match act {
        Some(x) if !x.beat.iter().chain(&x.downbeat).all(|v| v.is_finite()) => {
            diags.push(Diag::warning(
                "BEAT_NN_UNAVAILABLE",
                "Better beat detection gave unusable results for this song, so the standard detector was used.",
            ));
            model = None;
            None
        }
        x => x,
    };
    if let Some(act) = act {
        let nb = nn::beats_from(&act);
        beats = nb.beats;
        conf = nb.confidence;
        nn_feat = Some(meter::zscore(&nb.downbeat_feature));
        let mut ibi: Vec<i64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
        ibi.sort();
        if !ibi.is_empty() {
            tempo.period = ibi[(ibi.len() - 1) / 2] as f64 / HOP as f64;
            tempo.candidates = vec![(tempo.period, 1000)];
            tempo.ambiguity = 0;
        }
    } else if tempo.has_energy && !o.is_empty() && !silent {
        let mut tr = track_beats(o, &a.pcm, &tempo.local, tempo.period);
        if track::should_halve(o, &f.bf, &tr.kept, tempo.period) {
            tempo.period /= 2.0;
            tempo.local = tempo::local_for(o, tempo.period);
            tr = track_beats(o, &a.pcm, &tempo.local, tempo.period);
        }
        beats = tr.beats;
        flux_frames = tr.flux_frames;
        dropped = tr.dropped;
        let ratios = track::confidence_ratio(o, &beats, tempo.period);
        conf = ratios.iter().map(|&r| quantize::quantize_permille(r, 1.0, 6.0, &mut diags)).collect();
    }

    let feat = match nn_feat {
        Some(x) => x,
        None => meter::beat_features(&f, &beats, &flux_frames),
    };
    let (down, meter_per_beat) = meter::decode_segments(&feat, &beats);
    let onset_samples: Vec<i64> = onsets.iter().map(|x| x.1).collect();
    let inten = intensity(&a.pcm, &beats, &onset_samples, &meter_per_beat);
    let free = track::free_regions(&beats, &conf, a.pcm.len() as i64, &dropped);

    let mean_conf = if conf.is_empty() {
        0
    } else {
        round_div(conf.iter().map(|&c| c as i128).sum::<i128>(), conf.len() as i128) as u16
    };
    let cv = tempo_cv_permille(&beats);
    if !beats.is_empty() && mean_conf < 300 {
        diags.push(Diag::warning(
            "BEAT_LOW_CONFIDENCE",
            "The beat is hard to hear in this song, so jumps may feel loose.",
        ));
    }
    if tempo.ambiguity > 800 {
        diags.push(Diag::info(
            "BEAT_TEMPO_AMBIGUOUS",
            "This song could be counted twice as fast or half as fast. You can switch in the level settings.",
        ));
    }
    if !free.is_empty() {
        diags.push(Diag::info(
            "BEAT_FREE_REGIONS",
            "Parts of this song have no steady beat; those parts are free play.",
        ));
    }

    let onsets_json: Vec<Value> =
        onsets.iter().map(|&(_, s, v)| json!([s, quantize::quantize_permille(v, 0.0, 1.5, &mut diags)])).collect();
    let mut params = p.to_json();
    if let Some(m) = model {
        params["nn_weights"] = json!(m.weights_sha256);
    } else {
        params["tier"] = json!("classic");
    }
    let params_id = mpe_core::content_id(&params).unwrap_or_default();
    let tempo_bpm = if beats.is_empty() { 120_000 } else { bpm_milli(tempo.period) };
    let mut art = json!({
        "schema": "mpe.beats/1",
        "tier": if model.is_some() { "neural" } else { "classic" },
        "versions": { "ingest": mpe_ingest::INGEST_VERSION, "beat": BEAT_VERSION },
        "params_id": params_id,
        "audio": a.audio_ref(),
        "tempo_bpm_milli": tempo_bpm,
        "tempo_candidates": tempo.candidates.iter().map(|&(pf, w)| json!([bpm_milli(pf), w])).collect::<Vec<_>>(),
        "beats": beats,
        "beat_confidence": conf,
        "beat_intensity": inten,
        "downbeats": down,
        "onsets": onsets_json,
        "free_regions": free.iter().map(|&(a, b)| json!([a, b])).collect::<Vec<_>>(),
        "quality": { "mean_confidence": mean_conf, "tempo_cv_permille": cv, "half_double_ambiguity": tempo.ambiguity },
        "diagnostics": serde_json::to_value(&diags).unwrap_or(Value::Array(vec![])),
    });
    match mpe_core::content_id(&art) {
        Ok(id) => art["id"] = Value::String(id),
        Err(e) => {
            diags.push(Diag::error("BEAT_INTERNAL", format!("could not hash the beat artifact: {e}")));
            return Outcome::fail(diags);
        }
    }
    if let Some(m) = model {
        art["versions"]["nn_weights"] = json!(m.weights_sha256);
        art["id"] = Value::String(mpe_core::content_id(&art).unwrap_or_default());
    }
    Outcome::ok(Analysis { artifact: art, period_frames: tempo.period, tuning_cents: f.tuning_cents }, diags)
}

/// Coefficient of variation of inter-beat intervals ×1000 (population std).
pub fn tempo_cv_permille(beats: &[i64]) -> u32 {
    if beats.len() < 3 {
        return 0;
    }
    let ibi: Vec<f64> = beats.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let mut s = 0.0;
    for v in &ibi {
        s += v;
    }
    let mean = s / ibi.len() as f64;
    let mut q = 0.0;
    for v in &ibi {
        q += (v - mean) * (v - mean);
    }
    let sd = dmath::sqrt(q / ibi.len() as f64);
    dmath::round_half_even(1000.0 * sd / mean) as u32
}
