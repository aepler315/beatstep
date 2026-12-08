//! FP-03..06 report on rendered tier-2.2 songs with in-process variants.
//! `cargo run --release -p mpe-fingerprint --example fp_eval -- [songs]`
use mpe_fingerprint::*;
use mpe_songgen::variants as v;

fn ingest(x: &[f32], rate: u32) -> Vec<f32> {
    mpe_ingest::resample::resample(x, rate)
}

/// Encode with ffmpeg and decode back at 44.1 kHz (None when ffmpeg is missing or fails).
fn codec(x: &[f32], shift: i64, args: &[&str], ext: &str, tag: &str) -> Option<Vec<f32>> {
    use std::process::Command;
    let dir = std::env::temp_dir();
    let raw = dir.join(format!("fp_eval_{tag}.f32"));
    let enc = dir.join(format!("fp_eval_{tag}.{ext}"));
    let dec = dir.join(format!("fp_eval_{tag}_dec.f32"));
    let y = v::at_rate(&v::shift(x, shift), 44_100);
    let bytes: Vec<u8> = y.iter().flat_map(|s| s.to_le_bytes()).collect();
    std::fs::write(&raw, bytes).ok()?;
    let ok = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "f32le", "-ar", "44100", "-ac", "1", "-i"])
        .arg(&raw)
        .args(args)
        .arg(&enc)
        .status()
        .ok()?
        .success();
    if !ok {
        return None;
    }
    let ok = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-i"])
        .arg(&enc)
        .args(["-f", "f32le", "-ar", "44100", "-ac", "1"])
        .arg(&dec)
        .status()
        .ok()?
        .success();
    if !ok {
        return None;
    }
    let b = std::fs::read(&dec).ok()?;
    let z: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Some(ingest(&z, 44_100))
}

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(6);
    let songs: Vec<_> = mpe_songgen::corpus(n).into_iter().map(|(s, f)| mpe_songgen::render(s, f)).collect();
    let mut idx = Index::new();
    let mut prints = Vec::new();
    for (i, s) in songs.iter().enumerate() {
        let (r, fr) = records(&s.pcm);
        idx.insert(&format!("song{i}"), &r, fr);
        let o = mpe_beat::frontend::analyze(&s.pcm).onset;
        prints.push(Print::from_artifact(&excerpt(&r, fr, &o, None)).unwrap());
    }
    let mut off_err: Vec<f64> = Vec::new();
    let mut speed_err: Vec<(f64, i64)> = Vec::new();
    let mut speed_off: Vec<f64> = Vec::new();
    let mut codec_err: Vec<f64> = Vec::new();
    let mut id_ok = [0usize; 2];
    let mut id_n = [0usize; 2];
    for (i, s) in songs.iter().enumerate() {
        let x = &s.pcm;
        let mut cases: Vec<(&str, Vec<f32>, i64, f64)> = vec![
            ("shift+1.3s", v::shift(x, 28_665), 28_665, 1.0),
            ("trim-0.7s", v::shift(x, -15_435), -15_435, 1.0),
            ("gain-6", v::gain_db(&v::shift(x, 4_321), -6.0), 4_321, 1.0),
            ("noise30", v::noise(&v::shift(x, 3_210), 30.0, i as u64), 3_210, 1.0),
            ("noise20", v::noise(&v::shift(x, 3_210), 20.0, i as u64), 3_210, 1.0),
            ("44k", ingest(&v::at_rate(&v::shift(x, 1_000), 44_100), 44_100), 1_000, 1.0),
            ("48k", ingest(&v::at_rate(&v::shift(x, 2_222), 48_000), 48_000), 2_222, 1.0),
            ("+0.05%", v::speed(x, 1.0005), 0, 1.0005),
            ("-0.5%", v::speed(x, 0.995), 0, 0.995),
            ("+2%", v::speed(x, 1.02), 0, 1.02),
            ("-2%", v::speed(x, 0.98), 0, 0.98),
        ];
        // FP-05 proper: re-encodes (encoder delay is part of the offset the matcher must find,
        // so the truth is only the shift; decoders here trim the delay they know about)
        for (name, args, ext, sh) in [
            ("mp3-128", &["-c:a", "libmp3lame", "-b:a", "128k"][..], "mp3", 5_555i64),
            ("aac-128", &["-c:a", "aac", "-b:a", "128k"][..], "m4a", 6_666),
            ("opus-96", &["-c:a", "libopus", "-b:a", "96k"][..], "opus", 7_777),
            ("vorbis-q3", &["-c:a", "libvorbis", "-q:a", "3"][..], "ogg", 8_888),
        ] {
            if let Some(y) = codec(x, sh, args, ext, &format!("{i}_{name}")) {
                cases.push((name, y, sh, 1.0));
            }
        }
        for (name, y, truth_off, sp) in cases {
            let q = Query::new(&y, None);
            let m = match_one(&q, &prints[i]).value.unwrap();
            // s_bundle = s_query + offset; a shift of +n means s_bundle = s_query - n
            let err_ms = (m.offset_samples + truth_off) as f64 / 22.05;
            let want_ppm = ((sp - 1.0) * 1e6).round() as i64;
            println!(
                "song {i} {name:16} matched {} score {:5} off {:8} (err {err_ms:7.2} ms) speed {:6} ppm (want {want_ppm})",
                m.matched, m.score, m.offset_samples, m.speed_ppm
            );
            if sp == 1.0 {
                off_err.push(err_ms.abs());
                if ["mp3-128", "aac-128", "opus-96", "vorbis-q3"].contains(&name) {
                    codec_err.push(err_ms.abs());
                }
            } else {
                speed_off.push(err_ms.abs());
                speed_err.push(((m.speed_ppm - want_ppm).abs() as f64, want_ppm));
            }
            // identification from 10 s and 5 s pieces of this variant at 40 %
            for (k, secs) in [10usize, 5].iter().enumerate() {
                let a = y.len() * 2 / 5;
                let piece = &y[a..(a + secs * 22_050).min(y.len())];
                let r = idx.lookup(&Query::new(piece, Some(vec![]))).value.unwrap();
                id_n[k] += 1;
                if r.candidate.as_deref() == Some(&format!("song{i}")) {
                    id_ok[k] += 1;
                }
            }
        }
    }
    for (label, mut e) in
        [("all equal-speed", off_err), ("re-encodes (FP-05)", codec_err), ("speed-changed", speed_off)]
    {
        if e.is_empty() {
            continue;
        }
        e.sort_by(|a, b| a.total_cmp(b));
        let p = |q: f64| e[((e.len() - 1) as f64 * q).round() as usize];
        println!("offset error, {label}: median {:.2} ms, p95 {:.2} ms, max {:.2} ms", p(0.5), p(0.95), p(1.0));
    }
    let worst = speed_err.iter().map(|e| e.0).fold(0.0, f64::max);
    println!("speed error: worst {worst:.0} ppm");
    println!("identification: 10 s {}/{}, 5 s {}/{}", id_ok[0], id_n[0], id_ok[1], id_n[1]);
}
