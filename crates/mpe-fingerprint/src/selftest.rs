//! Determinism lines for the fingerprint module (04 sec 7, FP-01).

use crate::version;
use mpe_core::{content_id, sha256_hex};
use mpe_songgen::{render, variants as v};

/// The fixture: the first 40 s of tier-2.2 song 1.
pub fn fixture() -> Vec<f32> {
    let s = render(1, "ABABCB");
    s.pcm[..(40 * 22_050).min(s.pcm.len())].to_vec()
}

/// `(key, id)` lines: landmarks, excerpt, a match and version features.
pub fn fingerprint_lines() -> Vec<(String, String)> {
    let x = fixture();
    let (r, fr) = crate::records(&x);
    let f = mpe_beat::frontend::analyze(&x);
    let ex = crate::excerpt(&r, fr, &f.onset, None);
    let print = crate::Print::from_artifact(&ex).expect("excerpt");
    let y = v::gain_db(&v::shift(&x, 3_000), -3.0);
    let m = crate::match_one(&crate::Query::new(&y, None), &print).value.unwrap_or_default();
    let song = render(1, "ABABCB");
    let t = &song.truth;
    let fl = mpe_beat::frontend::analyze(&song.pcm);
    let d: Vec<i64> = t.downbeats.iter().map(|&k| k as i64).collect();
    let vf = version::features(&fl, &song.pcm, &t.beats, &d);
    let art = vf.to_artifact("sha256:0", 0);
    vec![
        ("fingerprint.songgen.1.records".into(), format!("sha256:{}", sha256_hex(crate::pack(&r).as_bytes()))),
        ("fingerprint.songgen.1.excerpt".into(), content_id(&ex).unwrap_or_default()),
        ("fingerprint.songgen.1.match".into(), content_id(&m.to_json()).unwrap_or_default()),
        ("version.songgen.1.features".into(), art["id"].as_str().unwrap_or("none").to_string()),
    ]
}

/// `audio <name> fingerprint <id>` for one decoded file.
pub fn audio_line(name: &str, pcm: &[f32]) -> String {
    let (r, fr) = crate::records(pcm);
    format!("audio {name} fingerprint {}", content_id(&crate::artifact(&r, fr, None)).unwrap_or_default())
}
