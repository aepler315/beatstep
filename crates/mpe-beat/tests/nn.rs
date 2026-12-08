//! Neural tier (05 sec 7) without the released weights: random weights with the official
//! tensor names and shapes test loading, the hash check and fallback (BEAT-11), chunking,
//! determinism (DET-05 part) and the post-processing.

use mpe_beat::nn::{self, weights};
use mpe_beat::{analyze_beats, analyze_beats_with, BeatParams, Tier};

const TINY: weights::Shape = weights::Shape { stem_dim: 16, head_dim: 16, transformer_dim: 64, n_layers: 1 };

fn clicks(seconds: f64, bpm: f64) -> Vec<f32> {
    let n = (seconds * 22_050.0) as usize;
    let mut x = vec![0.0f32; n];
    let p = 60.0 / bpm * 22_050.0;
    let mut t = 0.25 * 22_050.0;
    while (t as usize) < n {
        for k in 0..400usize.min(n - t as usize) {
            x[t as usize + k] += 0.6 * mpe_core::dmath::expf(-(k as f32) / 60.0) * if k % 2 == 0 { 1.0 } else { -1.0 };
        }
        t += p;
    }
    x
}

fn audio(pcm: Vec<f32>) -> mpe_ingest::CanonicalAudio {
    mpe_ingest::CanonicalAudio { pcm, file_sha256: "0".repeat(64) }
}

#[test]
fn beat11_hash_check_and_fallback() {
    let bytes = weights::random("tiny", TINY, 1);
    let sha = mpe_core::sha256_hex(&bytes);
    assert!(nn::load_verified(&bytes, &sha).is_ok());
    let mut bad = bytes.clone();
    let k = bad.len() - 5;
    bad[k] ^= 1;
    assert!(nn::load_verified(&bad, &sha).is_err(), "a changed file fails the hash check");
    assert!(weights::Weights::parse(&bytes[..bytes.len() / 2]).is_err(), "a cut file does not load");
    // Neural asked, no model: classic result and BEAT_NN_UNAVAILABLE.
    let a = audio(clicks(8.0, 120.0));
    let classic = analyze_beats(&a, &BeatParams::default());
    let asked = analyze_beats_with(&a, &BeatParams { tier: Tier::Neural }, None);
    assert!(asked.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"));
    assert_eq!(asked.value.unwrap().artifact["beats"], classic.value.unwrap().artifact["beats"]);
}

/// A tampered header whose shape multiplies past `usize` (or whose header length runs past
/// the address space on 32-bit targets) is a parse error, not an overflow panic.
#[test]
fn overflowing_tensor_shapes_are_an_error_not_a_panic() {
    let file = |shape: serde_json::Value, offset: serde_json::Value| {
        let head = serde_json::json!({
            "schema": "mpe.nn-weights/1",
            "model": "beat_this",
            "name": "tampered",
            "tensors": [{ "name": "w", "shape": shape, "offset": offset }],
        })
        .to_string();
        let mut b = weights::MAGIC.to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend((head.len() as u32).to_le_bytes());
        b.extend(head.as_bytes());
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        b.extend([0u8; 16]);
        b
    };
    for (shape, offset) in [
        (serde_json::json!([u64::MAX, 2]), serde_json::json!(0)),
        (serde_json::json!([1u64 << 32, 1u64 << 32, 1u64 << 32]), serde_json::json!(0)),
        (serde_json::json!([2]), serde_json::json!(u64::MAX)),
    ] {
        let e = weights::Weights::parse(&file(shape.clone(), offset.clone())).err();
        assert!(e.is_some(), "{shape} at {offset} was accepted");
    }
    assert!(weights::Weights::parse(&file(serde_json::json!([2, 2]), serde_json::json!(0))).is_ok());
    let mut long = file(serde_json::json!([1]), serde_json::json!(0));
    long[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(weights::Weights::parse(&long).is_err(), "a header length past the file is an error");
}

#[test]
fn mel_front_end() {
    let (t, m) = nn::mel::log_mel(&clicks(2.0, 120.0));
    assert_eq!(t, 2 * 22_050 / 441 + 1);
    assert_eq!(m.len(), t * 128);
    assert!(m.iter().all(|v| v.is_finite() && *v >= 0.0));
    let fb = nn::mel::filterbank();
    // every mel band has some weight, none below 30 Hz or above 11 kHz
    for b in 0..128 {
        assert!(fb.iter().any(|r| r[b] > 0.0), "band {b} is empty");
    }
    assert!(fb[0].iter().all(|&v| v == 0.0));
}

#[test]
fn det05_chunks_and_determinism() {
    let bytes = weights::random("tiny", TINY, 7);
    let w = weights::Weights::parse(&bytes).unwrap();
    let m = nn::BeatThis::from_weights(&w).unwrap();
    // 40 s: two chunks with the last one moved back to end at the end of the song
    let pcm = clicks(40.0, 100.0);
    let t0 = std::time::Instant::now();
    let a = nn::activations(&m, &pcm);
    let b = nn::activations(&m, &pcm);
    eprintln!("tiny model, 40 s: {:.2} s per run", t0.elapsed().as_secs_f64() / 2.0);
    assert_eq!(a.beat.len(), 40 * 50 + 1);
    assert!(a.beat.iter().chain(&a.downbeat).all(|v| v.is_finite() && *v > -1000.0), "every frame predicted");
    let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&a.beat), bits(&b.beat));
    let mut h = Vec::new();
    for v in a.beat.iter().chain(&a.downbeat) {
        h.extend(v.to_le_bytes());
    }
    eprintln!("activations sha256 {}", mpe_core::sha256_hex(&h));
    // a chunk computed alone equals the same frames inside the whole-song pass (keep_first)
    let (n, spect) = nn::mel::log_mel(&pcm);
    let (whole, _) = nn::model::predict(&m, &spect, n);
    let (part, _) = nn::model::predict(&m, &spect[..1494 * 128], 1494);
    assert_eq!(bits(&whole[..1488]), bits(&part[..1488]));
}

#[test]
fn neural_artifact_and_post_processing() {
    // peaks: threshold, ±3 window, earliest on ties
    let l = [-1.0, 0.5, 0.5, -1.0, -1.0, -1.0, -1.0, 2.0, 1.0, 3.0, -2.0];
    assert_eq!(nn::peaks(&l), vec![1, 9]);
    let bytes = weights::random("tiny", TINY, 3);
    let w = weights::Weights::parse(&bytes).unwrap();
    let m = nn::BeatThis::from_weights(&w).unwrap();
    let a = audio(clicks(12.0, 120.0));
    let o = analyze_beats_with(&a, &BeatParams { tier: Tier::Neural }, Some(&m));
    let art = o.value.unwrap().artifact;
    assert_eq!(art["tier"], "neural");
    assert_eq!(art["versions"]["nn_weights"], serde_json::json!(w.sha256));
    let beats: Vec<i64> = art["beats"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
    assert!(beats.windows(2).all(|p| p[1] > p[0]), "beats strictly increase");
    assert_eq!(art["beat_confidence"].as_array().unwrap().len(), beats.len());
    assert_eq!(art["id"], serde_json::json!(mpe_core::content_id(&art).unwrap()));
}

/// A malformed file with a zero-sized kernel (or head, or rotary table) is refused when the
/// model is built: inference used to divide by the zero kernel height and panic.
#[test]
fn zero_sized_layers_are_refused_when_loading() {
    let bytes = weights::random("tiny", TINY, 2);
    let load = || weights::Weights::parse(&bytes).unwrap();
    assert!(nn::BeatThis::from_weights(&load()).is_ok());
    let with = |name: &str, shape: Vec<usize>| {
        let mut w = load();
        let t = w.tensors.get_mut(name).unwrap();
        t.data = vec![0.0; shape.iter().product()];
        t.shape = shape;
        nn::BeatThis::from_weights(&w)
    };
    let (sd, hd) = (TINY.stem_dim, TINY.head_dim);
    for shape in [vec![sd, 1, 0, 3], vec![sd, 0, 4, 3], vec![0, 1, 4, 3]] {
        assert!(with("frontend.stem.conv2d.weight", shape.clone()).is_err(), "stem {shape:?}");
    }
    assert!(with("frontend.blocks.1.conv2d.weight", vec![4 * sd, 2 * sd, 0, 3]).is_err());
    // the rotary table may be stored; an empty one is refused, a full one is used
    let rope = |n: usize| {
        let mut w = load();
        let t = weights::Tensor { shape: vec![n], data: vec![0.5; n] };
        w.tensors.insert("transformer_blocks.rotary_embed.freqs".into(), t);
        nn::BeatThis::from_weights(&w)
    };
    assert!(rope(0).is_err());
    assert!(rope(hd / 2).is_ok());
    // a head of width 0: 3·heads·0 = 0 rows of to_qkv, which fit the old shape check
    let p = "transformer_blocks.layers.0.0";
    let mut z = load();
    for (n, s) in [
        (format!("{p}.to_qkv.weight"), vec![0, TINY.transformer_dim]),
        (format!("{p}.to_out.0.weight"), vec![TINY.transformer_dim, 0]),
    ] {
        let t = z.tensors.get_mut(&n).unwrap();
        t.data = Vec::new();
        t.shape = s;
    }
    assert!(nn::BeatThis::from_weights(&z).is_err());
}
