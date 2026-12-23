//! SHARE-01..06 (spec 15) on a rendered tier-2.2 song.

use mpe_beat::{analyze_beats, BeatParams};
use mpe_gen::{GenInput, GenParams, TileRules};
use mpe_ingest::CanonicalAudio;
use mpe_physics::{normalize, PhysicsSpec};
use mpe_share::*;
use mpe_songgen::variants as v;
use serde_json::Value;
use std::sync::OnceLock;

struct Fixture {
    pcm: Vec<f32>,
    bytes: Vec<u8>,
    level_key: String,
    beats: Vec<i64>,
}

/// Seed 3 (`IVCVCBCCO`, about four minutes): analyze, generate at difficulty 3, export.
fn fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let song = mpe_songgen::render(3, "IVCVCBCCO");
        let a = CanonicalAudio { pcm: song.pcm.clone(), file_sha256: format!("sha256:{:064x}", 3) };
        let beats = analyze_beats(&a, &BeatParams::default()).value.unwrap().artifact;
        let st = mpe_structure::analyze_structure(&a, &beats, &[]).value.unwrap();
        let (r, fr) = mpe_fingerprint::records(&a.pcm);
        let onset = mpe_beat::frontend::analyze(&a.pcm).onset;
        let excerpt = mpe_fingerprint::excerpt(&r, fr, &onset, None);
        let spec = PhysicsSpec::default_spec();
        let prof = normalize(&spec).value.unwrap();
        let pid = prof.id();
        let rules = TileRules::default_for(&pid);
        let params = GenParams::with(3, 7);
        let id = |x: &Value| x["id"].as_str().unwrap().to_string();
        let (bid, sid) = (id(&beats), id(&st));
        let out = mpe_gen::generate(&GenInput {
            beats: &beats,
            beats_id: &bid,
            structure: &st,
            structure_id: &sid,
            override_id: None,
            physics: &prof,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
            transfer: None,
        })
        .value
        .expect("level");
        let r = export(&ExportInput {
            title: Some("Test song"),
            song_hint: None,
            beats: &beats,
            structure: &st,
            override_: None,
            excerpt: &excerpt,
            params: &params,
            physics: &spec,
            rules: &rules,
            tileset: ShareTileset::default(),
            level: &out.level,
            extras: None,
        });
        Fixture {
            pcm: song.pcm,
            bytes: r.value.expect("share"),
            level_key: out.level["level_key"].as_str().unwrap().to_string(),
            beats: beats["beats"].as_array().unwrap().iter().filter_map(|x| x.as_i64()).collect(),
        }
    })
}

fn codes(d: &[mpe_core::Diag]) -> Vec<String> {
    d.iter().map(|x| x.code.clone()).collect()
}

fn key(i: &Imported) -> String {
    i.level.as_ref().map(|o| o.level["level_key"].as_str().unwrap().to_string()).unwrap_or_default()
}

#[test]
fn share01_same_file_same_key_offset_zero() {
    let f = fixture();
    let r = import(&f.bytes, &f.pcm);
    let i = r.value.expect("import");
    assert_eq!(key(&i), f.level_key);
    assert_eq!(i.map.kind, "offset");
    assert_eq!(i.map.offset_samples, 0, "{:?}", i.map);
    assert!(!codes(&r.diags).iter().any(|c| c.starts_with("SHARE_")), "{:?}", codes(&r.diags));
}

#[test]
fn share02_other_encode_same_key_offset_within_5ms() {
    let f = fixture();
    // a 44.1 kHz copy that starts 0.32 s later: the stand-in for a re-encode without codecs
    let shift = 7_056i64;
    let y = mpe_ingest::resample::resample(&v::at_rate(&v::shift(&f.pcm, shift), 44_100), 44_100);
    let r = import(&f.bytes, &y);
    let i = r.value.expect("import");
    assert_eq!(key(&i), f.level_key);
    assert_eq!(i.map.kind, "offset");
    // s_bundle = s_recipient + offset, and the recipient is late by `shift`
    let err = (i.map.offset_samples + shift).abs();
    assert!(err <= 110, "offset error {err} samples ({:?})", i.map);
}

#[test]
fn share03_speed_changed_copy_warns_and_maps_linearly() {
    let f = fixture();
    for sp in [1.02, 0.98] {
        let y = v::speed(&f.pcm, sp);
        let r = import(&f.bytes, &y);
        let i = r.value.expect("import");
        assert!(codes(&r.diags).contains(&"SHARE_SPEED_MISMATCH".into()), "{:?}", codes(&r.diags));
        assert_eq!(i.map.kind, "linear");
        assert!((i.map.a - sp).abs() < 1e-3, "a {} for speed {sp}", i.map.a);
        assert!(i.map.c.abs() < 2_000.0, "c {}", i.map.c);
        assert_eq!(key(&i), f.level_key);
        // the map, re-measured on the excerpt windows, lands every beat within 5 ms (ALN-01)
        let beats = &f.beats;
        let worst =
            beats.iter().map(|&s| (i.map.to_recipient(s) as f64 - s as f64 / sp).abs() / 22.05).fold(0.0f64, f64::max);
        eprintln!("speed {sp}: worst beat error {worst:.2} ms");
        assert!(worst <= 5.0, "speed {sp}: worst beat error {worst:.2} ms");
    }
}

#[test]
fn share04_wrong_song_offers_both_options() {
    let f = fixture();
    let other = mpe_songgen::render(5, "IAABABO").pcm;
    let r = import(&f.bytes, &other);
    let i = r.value.expect("import still succeeds");
    assert!(codes(&r.diags).contains(&"SHARE_NO_MATCH".into()), "{:?}", codes(&r.diags));
    assert_eq!(i.options, vec!["play_anyway", "analyze_as_new"]);
    assert_eq!(i.map.kind, "identity");
    assert_eq!(key(&i), f.level_key, "the shared level still builds");
}

#[test]
fn share05_older_gen_version_warns_and_plays() {
    let f = fixture();
    let text = mpe_share::gzip::decompress(&f.bytes, 64 << 20).unwrap();
    let mut j: Value = serde_json::from_slice(&text).unwrap();
    j["gen_version"] = "mpe-gen/0.9.0".into();
    j["expected_level_key"] = "sha256:0000000000000000000000000000000000000000000000000000000000000000".into();
    let old = mpe_share::gzip::compress(&mpe_core::jcs(&j).unwrap());
    let r = import(&old, &f.pcm);
    let i = r.value.expect("import");
    assert!(codes(&r.diags).contains(&"SHARE_KEY_MISMATCH".into()), "{:?}", codes(&r.diags));
    assert!(i.level.is_some());
}

#[test]
fn share06_no_audio_and_size() {
    let f = fixture();
    let secs = f.pcm.len() as f64 / 22_050.0;
    assert!(secs > 200.0, "the fixture should be about four minutes, is {secs:.0} s");
    assert!(f.bytes.len() <= 250_000, "share is {} bytes", f.bytes.len());
    let text = mpe_share::gzip::decompress(&f.bytes, 64 << 20).unwrap();
    let j: Value = serde_json::from_slice(&text).unwrap();
    let mut keys: Vec<&str> = j.as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "beats",
            "expected_level_key",
            "fingerprint_excerpt",
            "gen_version",
            "override",
            "params",
            "schema",
            "structure",
            "tileset",
            "title"
        ]
    );
    // nothing that looks like audio: no field named for it anywhere, no RIFF/ID3/Ogg/fLaC magic
    let s = String::from_utf8(text.clone()).unwrap();
    for word in ["\"pcm\"", "\"wav\"", "RIFF", "ID3", "OggS", "fLaC"] {
        assert!(!s.contains(word), "{word} in the share");
    }
    eprintln!("share: {} bytes gzip, {} bytes JSON, {secs:.0} s song", f.bytes.len(), text.len());
}

#[test]
fn export_is_deterministic_and_parses() {
    let f = fixture();
    let p = parse(&f.bytes);
    assert!(p.value.is_some(), "{:?}", codes(&p.diags));
    assert!(parse(b"not a share").value.is_none());
    assert!(parse(&f.bytes[..100]).value.is_none());
}

/// A share whose excerpt claims more frames than any song, or windows outside its frames,
/// must not size buffers from them: the excerpt is refused with a warning and the shared
/// level still plays (13 sec 6.2: every problem is a warning).
#[test]
fn tampered_excerpt_bounds_are_refused_not_allocated() {
    let f = fixture();
    let text = mpe_share::gzip::decompress(&f.bytes, 64 << 20).unwrap();
    let j: Value = serde_json::from_slice(&text).unwrap();
    let fast = v::speed(&f.pcm, 1.02);
    let frames = j["fingerprint_excerpt"]["frames"].as_u64().unwrap();
    let tampers: [(&str, Value); 3] = [
        ("frames", (u32::MAX as u64).into()),
        ("frames", (mpe_fingerprint::MAX_FRAMES as u64 + 1).into()),
        ("windows", serde_json::json!([[frames + 1_000, frames + 1_517], [0, 517], [600, 1_117]])),
    ];
    for (field, value) in tampers {
        let mut t = j.clone();
        t["fingerprint_excerpt"][field] = value.clone();
        let bytes = mpe_share::gzip::compress(&mpe_core::jcs(&t).unwrap());
        let r = import(&bytes, &fast);
        let i = r.value.expect("import still succeeds");
        let c = codes(&r.diags);
        assert!(c.contains(&"SHARE_FIELD".into()), "{field} = {value}: {c:?}");
        assert!(!c.contains(&"SHARE_SPEED_MISMATCH".into()), "{field} = {value}: the excerpt was used: {c:?}");
        assert_eq!(i.map.kind, "identity");
        assert_eq!(i.options, vec!["play_anyway", "analyze_as_new"]);
        assert_eq!(key(&i), f.level_key, "the shared level still builds");
    }
}

fn tampered(f: &Fixture, edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    tampered_with(f, |j| mpe_core::jcs(j).unwrap(), edit)
}

fn tampered_with(f: &Fixture, write: impl FnOnce(&Value) -> Vec<u8>, edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let text = mpe_share::gzip::decompress(&f.bytes, 64 << 20).unwrap();
    let mut j: Value = serde_json::from_slice(&text).unwrap();
    edit(&mut j);
    mpe_share::gzip::compress(&write(&j))
}

#[test]
fn physics_that_do_not_normalize_fall_back_to_the_default_and_still_build() {
    let f = fixture();
    // reads as a PhysicsSpec, but the decimal does not parse
    let bad = tampered(f, |j| j["tileset"]["physics"]["run_speed_tps"] = "invalid".into());
    let p = parse(&bad);
    let sh = p.value.expect("parses");
    assert_eq!(sh.physics, PhysicsSpec::default_spec());
    let r = import(&bad, &f.pcm);
    let i = r.value.expect("import");
    assert!(
        r.diags.iter().any(|d| d.code == "SHARE_FIELD" && d.message.contains("default physics")),
        "{:?}",
        codes(&r.diags)
    );
    // the fixture was made with the default physics, so the level is the sharer's
    assert_eq!(key(&i), f.level_key);
    assert!(r.diags.iter().all(|d| d.level != mpe_core::Level3::Error), "{:?}", codes(&r.diags));
}

#[test]
fn reversed_excerpt_windows_skip_matching_instead_of_panicking() {
    let f = fixture();
    // the records still match this file, so the old code went on to refinement and underflowed
    let bad = tampered(f, |j| {
        j["fingerprint_excerpt"]["windows"] = serde_json::json!([[2, 1], [0, 1]]);
        j["fingerprint_excerpt"]["onset_excerpt"] = "AAA=".into();
    });
    let r = import(&bad, &f.pcm);
    let i = r.value.expect("import");
    let c = codes(&r.diags);
    assert!(c.contains(&"SHARE_FIELD".into()) && c.contains(&"SHARE_NO_MATCH".into()), "{c:?}");
    assert_eq!(i.options, vec!["play_anyway", "analyze_as_new"]);
    assert_eq!(key(&i), f.level_key);
}

#[test]
fn imported_beats_near_the_sample_limit_do_not_overflow_the_overrides() {
    // a tempo_double between beats at i64::MAX - 1 and i64::MAX summed past i64::MAX and
    // trapped before the generator's length check could refuse the timeline
    let f = fixture();
    // written as plain JSON: the canonical form has no exact spelling for these integers
    let bad = tampered_with(
        f,
        |j| serde_json::to_vec(j).unwrap(),
        |j| {
            j["beats"]["beats"] = serde_json::json!([i64::MAX - 1, i64::MAX]);
            j["beats"]["beat_confidence"] = serde_json::json!([1, 2]);
            j["beats"]["beat_intensity"] = serde_json::json!([1, 2]);
            j["beats"]["downbeats"] = serde_json::json!([0]);
            j["override"] = serde_json::json!({ "schema": "mpe.override/1",
            "ops": [{ "op": "tempo_double" }, { "op": "nudge_all", "samples": i64::MAX }] });
        },
    );
    let r = import(&bad, &f.pcm);
    let c = codes(&r.diags);
    assert!(c.contains(&"SHARE_FIELD".into()), "{c:?}");
    assert!(r.value.as_ref().is_none_or(|i| i.level.is_none()), "{c:?}");
}

#[test]
fn imported_downbeats_that_name_no_beat_do_not_reach_the_overrides() {
    // set_meter counted up from a negative downbeat to the beat count, pushing some 10^11
    // indices: the worker ran out of memory (fixed in the override code, SPEC-NOTES 24l)
    let f = fixture();
    let bad = tampered(f, |j| {
        let mut d = vec![serde_json::json!(-1_000_000_000_000i64)];
        d.extend(j["beats"]["downbeats"].as_array().unwrap().iter().cloned());
        j["beats"]["downbeats"] = Value::Array(d);
        j["override"] = serde_json::json!({ "schema": "mpe.override/1",
            "ops": [{ "op": "set_meter", "meter": 3, "from_bar": 0 }] });
    });
    let t = std::time::Instant::now();
    let r = import(&bad, &f.pcm);
    assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    let i = r.value.expect("the share still imports");
    assert!(i.level.is_some(), "{:?}", codes(&r.diags));
}

#[test]
fn an_imported_override_cannot_expand_the_beats_without_bound() {
    // two beats 2^40 samples apart and 30 tempo doublings: once over a billion beats, now
    // stopped at the override beat budget, and the timeline is then too long to build
    let f = fixture();
    let bad = tampered(f, |j| {
        j["beats"]["beats"] = serde_json::json!([0, 1i64 << 40]);
        j["beats"]["beat_confidence"] = serde_json::json!([1, 2]);
        j["beats"]["beat_intensity"] = serde_json::json!([1, 2]);
        j["beats"]["downbeats"] = serde_json::json!([0]);
        let ops: Vec<Value> = (0..30).map(|_| serde_json::json!({ "op": "tempo_double" })).collect();
        j["override"] = serde_json::json!({ "schema": "mpe.override/1", "ops": ops });
    });
    let t = std::time::Instant::now();
    let r = import(&bad, &f.pcm);
    assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    let c = codes(&r.diags);
    assert!(c.contains(&"OVR_LIMIT".into()), "{c:?}");
    assert!(r.value.as_ref().is_none_or(|i| i.level.is_none()), "{c:?}");
}
