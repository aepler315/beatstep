//! Spec 15 ING-02, 03, 04, 06 (length limits) and 07 for `mpe-ingest`.
//! ING-05 and the silent half of ING-06 need beat analysis and live in `mpe-beat/tests`.

use mpe_core::dmath;
use mpe_ingest::{downmix, ingest_bytes, length_class, resample, Length, LONG_FILE_SECONDS, TOO_LONG_SECONDS};
use std::f64::consts::PI;
use std::path::PathBuf;

fn corpus(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/audio").join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn codes(d: &mpe_core::Diagnostics) -> Vec<String> {
    d.iter().map(|x| x.code.clone()).collect()
}

/// Index of the first canonical sample whose magnitude reaches a tenth of the peak.
fn first_onset(pcm: &[f32]) -> usize {
    let peak = pcm.iter().fold(0.0f32, |a, &v| a.max(v.abs()));
    pcm.iter().position(|&v| v.abs() >= 0.1 * peak).expect("signal has an onset")
}

#[test]
fn ing02_gapless_first_onset_within_1ms() {
    // FLAC is lossless, so its decode stands in for the WAV source (corpus/gen is not committed).
    let reference = ingest_bytes(&corpus("det_click_44k.flac"), Some("flac"));
    let reference = reference.value.expect("flac decodes");
    let r0 = first_onset(&reference.canonical.pcm);
    for (file, ext) in [("det_click_44k.mp3", "mp3"), ("det_click_44k_aac.m4a", "m4a")] {
        let out = ingest_bytes(&corpus(file), Some(ext));
        let ing = out.value.unwrap_or_else(|| panic!("{file} decodes: {:?}", codes(&out.diags)));
        assert!(ing.meta["encoder_delay_trimmed"].as_u64().unwrap_or(0) > 0, "{file}: encoder delay trimmed");
        let o = first_onset(&ing.canonical.pcm);
        let diff = o.abs_diff(r0);
        assert!(diff <= 22, "{file}: first onset at {o}, reference {r0} ({diff} samples apart, limit 22)");
    }
}

#[test]
fn ing03_downmix_is_channel_order_sum() {
    for ch in 1..=8usize {
        let frames = 257;
        let x: Vec<f32> = (0..frames * ch).map(|i| ((i * 7919) % 2003) as f32 / 1001.0 - 1.0).collect();
        let y = downmix::downmix(&x, ch);
        assert_eq!(y.len(), frames);
        for (n, &v) in y.iter().enumerate() {
            let mut s = 0.0f32;
            for c in 0..ch {
                s += x[n * ch + c];
            }
            let want = if ch == 1 { s } else { s / ch as f32 };
            assert_eq!(v.to_bits(), want.to_bits(), "channels {ch}, frame {n}");
        }
    }
}

fn tone(fs: u32, hz: f64, secs: f64) -> Vec<f32> {
    let n = (fs as f64 * secs) as usize;
    (0..n).map(|i| (0.5 * dmath::sin(2.0 * PI * hz * i as f64 / fs as f64)) as f32).collect()
}

/// RMS over the middle half, away from the filter's edge transients.
fn mid_rms(x: &[f32]) -> f64 {
    let a = x.len() / 4;
    let b = x.len() - a;
    let s: f64 = x[a..b].iter().map(|&v| (v as f64) * (v as f64)).sum();
    dmath::sqrt(s / (b - a) as f64)
}

#[test]
fn ing04_resampler_length_passband_stopband() {
    let input_rms = 0.5 / dmath::sqrt(2.0);
    for fs in [44_100u32, 48_000, 32_000, 96_000] {
        let x = tone(fs, 1000.0, 2.0);
        let (l, m) = resample::ratio(fs);
        let y = resample::resample(&x, fs);
        let want = (x.len() as u64 * l).div_ceil(m) as usize;
        assert_eq!(y.len(), want, "{fs} Hz: length ceil(N*L/M)");
        let db = 20.0 * dmath::log10(mid_rms(&y) / input_rms);
        assert!(db.abs() <= 0.1, "{fs} Hz: 1 kHz changed by {db:.4} dB");

        let z = resample::resample(&tone(fs, 13_000.0, 2.0), fs);
        let att = 20.0 * dmath::log10(mid_rms(&z) / input_rms);
        assert!(att <= -60.0, "{fs} Hz: 13 kHz only attenuated {att:.1} dB");
    }
}

#[test]
fn ing06_length_limits() {
    let rate = 44_100u32;
    let r = u64::from(rate);
    assert_eq!(length_class(r * 25 * 60, rate), Length::Long, "25 minutes warns");
    assert_eq!(length_class(r * LONG_FILE_SECONDS, rate), Length::Normal, "exactly 20 minutes is fine");
    assert_eq!(length_class(r * (LONG_FILE_SECONDS + 1), rate), Length::Long);
    assert_eq!(length_class(r * (TOO_LONG_SECONDS + 1), rate), Length::TooLong);
    assert_eq!(length_class(8_000 * 25 * 60, 8_000), Length::Long);
}

#[test]
fn ing06_long_file_warns_end_to_end() {
    // 20 min 1 s of silence at the lowest accepted rate keeps the buffer small (4.8 M samples).
    let rate = mpe_ingest::MIN_SOURCE_RATE;
    let pcm = vec![0.0f32; (rate as usize) * (LONG_FILE_SECONDS as usize + 1)];
    let out = mpe_ingest::ingest_pcm(b"long", rate, 1, pcm);
    let c = codes(&out.diags);
    assert!(c.contains(&"ING_LONG_FILE".to_string()), "{c:?}");
    assert!(out.value.is_some());
}

#[test]
fn ing07_truncated_files_report_partial_decode() {
    for (file, ext) in [
        ("det_click_44k.mp3", "mp3"),
        ("det_bass_22k_vbr.mp3", "mp3"),
        ("det_click_44k.flac", "flac"),
        ("det_click_44k.ogg", "ogg"),
    ] {
        let full = corpus(file);
        for frac in [3usize, 5, 7, 9] {
            let cut = full.len() * frac / 10 + 77;
            let out = ingest_bytes(&full[..cut], Some(ext));
            let c = codes(&out.diags);
            assert!(c.contains(&"ING_PARTIAL_DECODE".to_string()), "{file} cut at {frac}/10: {c:?}");
            let ing = out.value.unwrap_or_else(|| panic!("{file} cut at {frac}/10 keeps the readable part"));
            assert!(!ing.canonical.pcm.is_empty());
        }
    }
}

#[test]
fn ing07_whole_files_are_not_partial() {
    for (file, ext) in [
        ("det_click_44k.mp3", "mp3"),
        ("det_bass_22k_vbr.mp3", "mp3"),
        ("det_click_44k.flac", "flac"),
        ("det_click_44k.ogg", "ogg"),
        ("det_click_44k_aac.m4a", "m4a"),
        ("det_click_44k_alac.m4a", "m4a"),
        ("det_gap_32k.flac", "flac"),
        ("det_kit_48k.ogg", "ogg"),
    ] {
        let out = ingest_bytes(&corpus(file), Some(ext));
        assert!(out.diags.is_empty(), "{file}: {:?}", codes(&out.diags));
    }
}

#[test]
fn ing08_regression_absurd_sample_rates_are_refused_quickly() {
    // A fuzzed M4A claimed 15 510 596 Hz and took 33 s and a gigabyte-sized kernel.
    for rate in [1u32, 3_999, 384_001, 15_510_596, 4_294_967_291] {
        let t = std::time::Instant::now();
        let out = mpe_ingest::ingest_pcm(b"odd", rate, 1, vec![0.1f32; 1000]);
        assert!(out.value.is_none(), "{rate} Hz refused");
        assert!(codes(&out.diags).contains(&"ING_UNSUPPORTED".to_string()));
        assert!(t.elapsed().as_secs() < 1);
    }
    // The slowest accepted rate: an awkward one at the top of the range.
    let t = std::time::Instant::now();
    let out = mpe_ingest::ingest_pcm(b"odd", 383_999, 1, vec![0.1f32; 383_999]);
    assert!(out.value.is_some());
    assert!(t.elapsed().as_secs() < 10, "383 999 Hz took {:?}", t.elapsed());
}

/// The same Ogg file with every page moved to another logical stream serial (CRCs redone),
/// so two copies can be chained.
fn ogg_with_serial(b: &[u8], serial: u32) -> Vec<u8> {
    fn crc(page: &[u8]) -> u32 {
        let mut c = 0u32;
        for &x in page {
            c ^= (x as u32) << 24;
            for _ in 0..8 {
                c = if c & 0x8000_0000 != 0 { (c << 1) ^ 0x04c1_1db7 } else { c << 1 };
            }
        }
        c
    }
    let mut out = b.to_vec();
    let mut at = 0;
    while at + 27 <= out.len() && &out[at..at + 4] == b"OggS" {
        let segs = out[at + 26] as usize;
        let body: usize = out[at + 27..at + 27 + segs].iter().map(|&s| s as usize).sum();
        let end = at + 27 + segs + body;
        out[at + 14..at + 18].copy_from_slice(&serial.to_le_bytes());
        out[at + 22..at + 26].fill(0);
        let c = crc(&out[at..end]);
        out[at + 22..at + 26].copy_from_slice(&c.to_le_bytes());
        at = end;
    }
    assert_eq!(at, out.len(), "walked every page");
    out
}

#[test]
fn ing07_chained_ogg_streams_are_all_decoded() {
    let one = corpus("det_click_44k.ogg");
    let single = ingest_bytes(&one, Some("ogg")).value.unwrap().canonical.pcm.len();
    let mut chained = ogg_with_serial(&one, 0x1111_1111);
    chained.extend(ogg_with_serial(&one, 0x2222_2222));
    let out = ingest_bytes(&chained, Some("ogg"));
    assert!(out.diags.is_empty(), "{:?}", codes(&out.diags));
    let got = out.value.unwrap().canonical.pcm.len();
    assert!(got.abs_diff(2 * single) < 64, "{got} vs twice {single}");
}

#[test]
fn ing07_chained_ogg_with_another_rate_keeps_the_first_part_as_partial() {
    let first = corpus("det_click_44k.ogg");
    let single = ingest_bytes(&first, Some("ogg")).value.unwrap().canonical.pcm.len();
    let mut chained = ogg_with_serial(&first, 0x1111_1111);
    chained.extend(ogg_with_serial(&corpus("det_kit_48k.ogg"), 0x2222_2222));
    let out = ingest_bytes(&chained, Some("ogg"));
    assert!(codes(&out.diags).contains(&"ING_PARTIAL_DECODE".to_string()), "{:?}", codes(&out.diags));
    let got = out.value.unwrap().canonical.pcm.len();
    assert!(got.abs_diff(single) < 64, "{got} vs {single}");
}
