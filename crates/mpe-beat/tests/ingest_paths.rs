//! Spec 15 ING-05 (browser fallback still yields an analysis) and ING-06 (silent file).

use mpe_beat::{analyze_beats, BeatParams};
use std::path::PathBuf;

fn corpus(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/audio").join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn has(d: &mpe_core::Diagnostics, code: &str) -> bool {
    d.iter().any(|x| x.code == code)
}

#[test]
fn ing05_browser_fallback_decode_path() {
    // Stand in for the browser: decode the FLAC here and hand its PCM to ingest_pcm, as the
    // web app does with WebAudio's output for files Symphonia cannot read (Opus).
    let opus = corpus("det_click_44k.opus");
    let canon = mpe_ingest::ingest_bytes(&opus, Some("opus"));
    assert!(has(&canon.diags, "ING_UNSUPPORTED"), "Opus is outside the canonical decoder");

    let flac = mpe_ingest::ingest_bytes(&corpus("det_click_44k.flac"), Some("flac")).value.expect("flac decodes");
    let src = flac.source;
    let out = mpe_ingest::ingest_pcm(&opus, src.rate, src.channels, src.data);
    assert!(has(&out.diags, "ING_NONCANONICAL_DECODE"));
    let ing = out.value.expect("fallback ingests");
    assert_eq!(ing.meta["decode_path"], "browser_fallback");

    let a = analyze_beats(&ing.canonical, &BeatParams::default());
    let a = a.value.expect("analysis runs on fallback audio");
    assert!(a.artifact["beats"].as_array().map(|b| b.len()).unwrap_or(0) > 16, "beats found");
}

#[test]
fn ing06_silent_file_is_free_play() {
    let rate = 44_100u32;
    let pcm = vec![0.0f32; rate as usize * 20 * 2];
    let out = mpe_ingest::ingest_pcm(b"silence", rate, 2, pcm);
    assert!(has(&out.diags, "ING_SILENT"));
    let ing = out.value.expect("silent file still ingests");
    let a = analyze_beats(&ing.canonical, &BeatParams::default()).value.expect("analysis runs");
    assert_eq!(a.artifact["beats"].as_array().map(|b| b.len()), Some(0), "no beats");
    let free = a.artifact["free_regions"].as_array().expect("free_regions");
    assert!(!free.is_empty(), "the whole file is a free region");
    let total = ing.canonical.frames() as i64;
    assert_eq!(free[0][0].as_i64(), Some(0));
    assert_eq!(free.last().and_then(|r| r[1].as_i64()), Some(total));
}

#[test]
fn ing06_quiet_clicks_below_silence_threshold_are_free_play() {
    // A steady click track at -100 dBFS: ingest calls it silent, so analysis must not track it.
    let rate = 44_100u32;
    let mut pcm = vec![0.0f32; rate as usize * 20];
    for (i, v) in pcm.iter_mut().enumerate() {
        if i % (rate as usize / 2) < 64 {
            *v = 1.0e-5;
        }
    }
    let out = mpe_ingest::ingest_pcm(b"quiet clicks", rate, 1, pcm);
    assert!(has(&out.diags, "ING_SILENT"));
    let ing = out.value.expect("quiet file still ingests");
    let a = analyze_beats(&ing.canonical, &BeatParams::default()).value.expect("analysis runs");
    assert_eq!(a.artifact["beats"].as_array().map(|b| b.len()), Some(0), "no beats");
    let free = a.artifact["free_regions"].as_array().expect("free_regions");
    let total = ing.canonical.frames() as i64;
    assert_eq!(free.len(), 1, "{free:?}");
    assert_eq!(free[0][0].as_i64(), Some(0));
    assert_eq!(free[0][1].as_i64(), Some(total));
}
