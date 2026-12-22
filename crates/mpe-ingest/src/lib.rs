//! `mpe-ingest`: turn an audio file into canonical 22 050 Hz mono PCM (spec 05 sec 2).

pub mod decode;
pub mod downmix;
pub mod resample;

use mpe_core::{dmath, Diag, Diagnostics, Outcome, SR};
use serde_json::{json, Value};

pub use decode::SourcePcm;

pub const INGEST_VERSION: &str = "mpe-ingest/1.0.0";

/// Canonical analysis audio: 22 050 Hz mono f32, held in memory only.
#[derive(Debug, Clone)]
pub struct CanonicalAudio {
    pub pcm: Vec<f32>,
    /// `sha256:` + hex of the original file bytes.
    pub file_sha256: String,
}

impl CanonicalAudio {
    pub fn frames(&self) -> u64 {
        self.pcm.len() as u64
    }
    /// `audio_ref` as artifacts carry it.
    pub fn audio_ref(&self) -> Value {
        json!({ "file_sha256": self.file_sha256, "canonical_frames": self.frames() })
    }
}

#[derive(Debug, Clone)]
pub struct Ingested {
    /// Native-rate PCM for playback (13 sec 2).
    pub source: SourcePcm,
    pub canonical: CanonicalAudio,
    /// `mpe.audio-meta/1` artifact with its id.
    pub meta: Value,
}

/// Over 20 minutes: warn (memory on phones).
pub const LONG_FILE_SECONDS: u64 = 20 * 60;
/// Over 3 hours or 2^31 canonical samples: error.
pub const TOO_LONG_SECONDS: u64 = 3 * 3600;
/// Peak below this many dBFS counts as silent.
pub const SILENT_DBFS: f64 = -90.0;
/// Source rates the resampler accepts. The kernel has `32·M + 1` taps, so a damaged header
/// with a rate in the millions would take seconds and gigabytes to build (found by ING-08).
pub const MIN_SOURCE_RATE: u32 = 4_000;
pub const MAX_SOURCE_RATE: u32 = 384_000;

fn file_sha256(bytes: &[u8]) -> String {
    format!("sha256:{}", mpe_core::sha256_hex(bytes))
}

fn ext_of(name: Option<&str>) -> Option<&str> {
    name.and_then(|n| n.rsplit_once('.')).map(|(_, e)| e)
}

/// Decode a file's bytes with the canonical decoder. `name` is only a hint for the probe.
pub fn ingest_bytes(bytes: &[u8], name: Option<&str>) -> Outcome<Ingested> {
    let mut diags = Diagnostics::new();
    let d = match decode::decode(bytes, ext_of(name)) {
        Ok(d) => d,
        Err(decode::DecodeFailure::Unsupported(why)) => {
            diags.push(Diag::error(
                "ING_UNSUPPORTED",
                format!(
                    "The built-in decoder can't read this file ({why}). The app can decode it in the browser instead."
                ),
            ));
            return Outcome::fail(diags);
        }
    };
    if d.too_long {
        diags.push(Diag::error("ING_TOO_LONG", "This file is too long to analyze without running out of memory."));
        return Outcome::fail(diags);
    }
    if d.partial {
        diags.push(Diag::warning("ING_PARTIAL_DECODE", "Part of this file is damaged; the readable part was used."));
    }
    if d.lossy && !d.gapless_info {
        diags.push(Diag::info(
            "ING_NO_GAPLESS_INFO",
            "The file does not say how much encoder padding it has, so nothing was trimmed.",
        ));
    }
    let extra = json!({
        "container": d.container,
        "codec": d.codec,
        "encoder_delay_trimmed": d.delay_trimmed,
        "decode_path": "canonical",
    });
    finish(d.pcm, file_sha256(bytes), bytes.len() as u64, extra, diags)
}

/// Browser fallback (05 sec 2.4): PCM decoded outside the canonical path.
pub fn ingest_pcm(file_bytes: &[u8], rate: u32, channels: usize, interleaved: Vec<f32>) -> Outcome<Ingested> {
    let mut diags = Diagnostics::new();
    diags.push(Diag::warning(
        "ING_NONCANONICAL_DECODE",
        "This file was decoded by your browser, so the level may differ slightly on other devices. Sharing still works because the share file carries the analysis.",
    ));
    if rate == 0 || channels == 0 {
        diags.push(Diag::error("ING_UNSUPPORTED", "The decoded audio has no sample rate or channels."));
        return Outcome::fail(diags);
    }
    let extra = json!({ "container": "other", "codec": "browser", "encoder_delay_trimmed": 0, "decode_path": "browser_fallback" });
    let pcm = SourcePcm { rate, channels, data: interleaved };
    finish(pcm, file_sha256(file_bytes), file_bytes.len() as u64, extra, diags)
}

/// True when a peak in dBFS ×100 counts as silent (05 sec 2.5: below `SILENT_DBFS`).
pub fn is_silent_peak_x100(peak_x100: i64) -> bool {
    peak_x100 < (SILENT_DBFS * 100.0) as i64
}

/// True when the canonical signal is silent by the same test ingest uses for `ING_SILENT`.
pub fn is_silent(canon: &[f32]) -> bool {
    let mut peak = 0.0f64;
    for &v in canon {
        let a = (v as f64).abs();
        if a > peak {
            peak = a;
        }
    }
    is_silent_peak_x100(db_x100(peak))
}

fn db_x100(v: f64) -> i64 {
    if v <= 0.0 {
        return -20000;
    }
    let db = 20.0 * dmath::log10(v);
    (dmath::round_half_even(db * 100.0) as i64).clamp(-20000, 2000)
}

/// How a file's length compares with the limits in 05 sec 2.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length {
    Normal,
    /// Over `LONG_FILE_SECONDS`: warn.
    Long,
    /// Over `TOO_LONG_SECONDS` or 2^31 canonical samples: refuse.
    TooLong,
}

/// Classify `frames` source frames at `rate` Hz (`rate` must be non-zero).
pub fn length_class(frames: u64, rate: u32) -> Length {
    let secs = frames / u64::from(rate);
    let (l, m) = resample::ratio(rate);
    let canon_frames = resample::out_len(frames as usize, l, m) as u64;
    if secs > TOO_LONG_SECONDS || canon_frames > (1u64 << 31) {
        Length::TooLong
    } else if secs > LONG_FILE_SECONDS {
        Length::Long
    } else {
        Length::Normal
    }
}

fn finish(pcm: SourcePcm, sha: String, file_bytes: u64, extra: Value, mut diags: Diagnostics) -> Outcome<Ingested> {
    if !(MIN_SOURCE_RATE..=MAX_SOURCE_RATE).contains(&pcm.rate) {
        diags.push(Diag::error(
            "ING_UNSUPPORTED",
            format!("This file says its sample rate is {} Hz, which is outside 4 000 to 384 000 Hz.", pcm.rate),
        ));
        return Outcome::fail(diags);
    }
    let frames = pcm.frames() as u64;
    match length_class(frames, pcm.rate) {
        Length::TooLong => {
            diags.push(Diag::error("ING_TOO_LONG", "This file is longer than 3 hours, which would run out of memory."));
            return Outcome::fail(diags);
        }
        Length::Long => {
            diags.push(Diag::warning("ING_LONG_FILE", "This file is over 20 minutes; analysis may be slow on phones."));
        }
        Length::Normal => {}
    }
    let mono = downmix::downmix(&pcm.data, pcm.channels);
    let canon = resample::resample(&mono, pcm.rate);
    drop(mono);

    // Peak and RMS of the canonical signal; RMS sums left to right in f64.
    let mut peak = 0.0f64;
    let mut sq = 0.0f64;
    for &v in &canon {
        let a = (v as f64).abs();
        if a > peak {
            peak = a;
        }
        sq += (v as f64) * (v as f64);
    }
    let rms = if canon.is_empty() { 0.0 } else { dmath::sqrt(sq / canon.len() as f64) };
    let peak_x100 = db_x100(peak);
    if is_silent_peak_x100(peak_x100) {
        diags.push(Diag::warning("ING_SILENT", "This file is silent, so the level will be free play."));
    }

    let mut meta = json!({
        "schema": "mpe.audio-meta/1",
        "file_sha256": sha,
        "file_bytes": file_bytes,
        "source_rate": pcm.rate,
        "source_channels": pcm.channels,
        "source_frames": frames,
        "canonical_rate": SR,
        "canonical_frames": canon.len() as u64,
        "ingest_version": INGEST_VERSION,
        "peak_dbfs_x100": peak_x100,
        "rms_dbfs_x100": db_x100(rms),
        "diagnostics": serde_json::to_value(&diags).unwrap_or(Value::Array(vec![])),
    });
    if let (Value::Object(m), Value::Object(e)) = (&mut meta, extra) {
        m.extend(e);
    }
    let id = match mpe_core::content_id(&meta) {
        Ok(id) => id,
        Err(e) => {
            diags.push(Diag::error("ING_INTERNAL", format!("could not hash AudioMeta: {e}")));
            return Outcome::fail(diags);
        }
    };
    meta["id"] = Value::String(id);
    let canonical = CanonicalAudio { pcm: canon, file_sha256: meta["file_sha256"].as_str().unwrap_or("").to_string() };
    Outcome::ok(Ingested { source: pcm, canonical, meta }, diags)
}

/// One-line report used by the determinism harness and the codec checks:
/// `{"meta": AudioMeta, "pcm_sha256": sha256 of the canonical f32 little-endian bytes,
///   "source_sha256": same over the source PCM, "diagnostics": [...]}`.
pub fn ingest_report(bytes: &[u8], name: Option<&str>) -> Value {
    let out = ingest_bytes(bytes, name);
    match out.value {
        Some(ing) => json!({
            "meta": ing.meta,
            "pcm_sha256": pcm_sha256(&ing.canonical.pcm),
            "source_sha256": pcm_sha256(&ing.source.data),
            "diagnostics": out.diags,
        }),
        None => json!({ "meta": null, "diagnostics": out.diags }),
    }
}

/// `sha256:` over the little-endian bytes of an f32 buffer.
pub fn pcm_sha256(x: &[f32]) -> String {
    let mut b = Vec::with_capacity(x.len() * 4);
    for v in x {
        b.extend_from_slice(&v.to_le_bytes());
    }
    format!("sha256:{}", mpe_core::sha256_hex(&b))
}
