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

/// Weights whose layer shapes do not chain (a stem that takes two channels, a block that takes
/// more channels than the one before makes, a projection or feed-forward layer of the wrong
/// width) parse, and used to load and then read past a buffer, or a row, on the first
/// non-silent audio. They are refused when the model is built, and the analysis falls back to
/// the classic result with `BEAT_NN_UNAVAILABLE` (BEAT-11).
#[test]
fn incompatible_layer_shapes_are_refused_when_loading() {
    let bytes = weights::random("tiny", TINY, 4);
    let (sd, td) = (TINY.stem_dim, TINY.transformer_dim);
    // the file as written to disk, with one tensor replaced (zeros of the new shape)
    let file = |swap: &[(&str, Vec<usize>)]| {
        let w = weights::Weights::parse(&bytes).unwrap();
        let tensors: Vec<(String, Vec<usize>, Vec<f32>)> = w
            .tensors
            .iter()
            .map(|(n, t)| match swap.iter().find(|(s, _)| s == n) {
                Some((_, shape)) => (n.clone(), shape.clone(), vec![0.0; shape.iter().product()]),
                None => (n.clone(), t.shape.clone(), t.data.clone()),
            })
            .collect();
        weights::Weights::write("mismatch", w.header["hparams"].clone(), &tensors)
    };
    type Swap = Vec<(&'static str, Vec<usize>)>;
    let cases: [(&str, Swap); 6] = [
        ("stem with two input channels", vec![("frontend.stem.conv2d.weight", vec![sd, 2, 4, 3])]),
        // block 1 makes 4·sd channels; block 2 is told it gets 3·sd
        ("block conv after a mismatched block", vec![("frontend.blocks.2.conv2d.weight", vec![8 * sd, 3 * sd, 2, 3])]),
        // a partial transformer narrower than the channels it is given
        (
            "partial attention",
            vec![
                ("frontend.blocks.1.partial.attnT.norm.gamma", vec![sd]),
                ("frontend.blocks.1.partial.attnT.to_qkv.weight", vec![3 * sd, sd]),
                ("frontend.blocks.1.partial.attnT.to_gates.weight", vec![1, sd]),
                ("frontend.blocks.1.partial.attnT.to_gates.bias", vec![1]),
                ("frontend.blocks.1.partial.attnT.to_out.0.weight", vec![sd, sd]),
            ],
        ),
        ("projection", vec![("frontend.linear.weight", vec![td, 8 * sd * 4 + 1])]),
        ("feed-forward output", vec![("transformer_blocks.layers.0.1.net.4.weight", vec![td, 5 * td])]),
        ("gates", vec![("transformer_blocks.layers.0.0.to_gates.weight", vec![td / 16, td + 8])]),
    ];
    let ok = weights::Weights::parse(&file(&[])).unwrap();
    let m = nn::BeatThis::from_weights(&ok).expect("the unchanged file loads");
    let a = audio(clicks(8.0, 120.0));
    let classic = analyze_beats(&a, &BeatParams::default()).value.unwrap().artifact;
    assert_eq!(
        analyze_beats_with(&a, &BeatParams { tier: Tier::Neural }, Some(&m)).value.unwrap().artifact["tier"],
        "neural"
    );
    for (what, swap) in cases {
        let w = weights::Weights::parse(&file(&swap)).unwrap_or_else(|e| panic!("{what}: the file parses: {e}"));
        let model = nn::BeatThis::from_weights(&w);
        assert!(model.is_err(), "{what}: loaded");
        eprintln!("{what}: {}", model.as_ref().err().unwrap());
        let r = analyze_beats_with(&a, &BeatParams { tier: Tier::Neural }, model.as_ref().ok());
        assert!(r.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"), "{what}");
        let art = r.value.expect("classic result").artifact;
        assert_eq!(art["tier"], "classic", "{what}");
        for k in ["beats", "downbeats", "onsets"] {
            assert_eq!(art[k], classic[k], "{what}: {k}");
        }
    }
}

/// The rotary table must match the head size exactly: a longer stored table used to be read
/// with the wrong row stride.
#[test]
fn rotary_table_must_match_the_head_size() {
    let bytes = weights::random("tiny", TINY, 5);
    let rope = |n: usize| {
        let mut w = weights::Weights::parse(&bytes).unwrap();
        let t = weights::Tensor { shape: vec![n], data: vec![0.5; n] };
        w.tensors.insert("transformer_blocks.rotary_embed.freqs".into(), t);
        nn::BeatThis::from_weights(&w)
    };
    let hd = TINY.head_dim;
    assert!(rope(hd / 2).is_ok());
    assert!(rope(hd / 2 - 1).is_err());
    assert!(rope(hd / 2 + 1).is_err());
}

/// A weights file with a NaN or an infinity parses no further: inference turned a NaN bias into
/// NaN logits, which `peaks` kept, so the result was a 50 Hz beat grid instead of a refusal and
/// the classic fallback (BEAT-11, 04 on NaN).
#[test]
fn non_finite_weights_are_refused_when_loading() {
    let bytes = weights::random("tiny", TINY, 5);
    let w = weights::Weights::parse(&bytes).unwrap();
    let target = "task_heads.beat_downbeat_lin.bias";
    assert!(w.tensors.contains_key(target));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let tensors: Vec<(String, Vec<usize>, Vec<f32>)> = w
            .tensors
            .iter()
            .map(|(n, t)| {
                let mut d = t.data.clone();
                if n == target {
                    d[0] = bad;
                }
                (n.clone(), t.shape.clone(), d)
            })
            .collect();
        let file = weights::Weights::write("non-finite", w.header["hparams"].clone(), &tensors);
        let e = weights::Weights::parse(&file).err().unwrap_or_else(|| panic!("{bad} loaded"));
        assert!(e.contains(target) && e.contains("finite"), "{e}");
    }
}

/// A finite but negative batch-norm variance passed the finite check, and its square root put
/// NaN into the logits: a dense beat grid instead of the classic fallback (04 on NaN).
#[test]
fn negative_batch_norm_variances_are_refused_when_loading() {
    let bytes = weights::random("tiny", TINY, 5);
    let w = weights::Weights::parse(&bytes).unwrap();
    let vars: Vec<String> = w.tensors.keys().filter(|n| n.ends_with(".running_var")).cloned().collect();
    assert!(!vars.is_empty());
    let a = audio(clicks(8.0, 120.0));
    let classic = analyze_beats(&a, &BeatParams::default()).value.unwrap().artifact;
    let with = |name: &str, i: usize, x: f32, also: Option<(&str, f32)>| {
        let tensors: Vec<(String, Vec<usize>, Vec<f32>)> = w
            .tensors
            .iter()
            .map(|(n, t)| {
                let mut d = t.data.clone();
                if n == name {
                    d[i] = x;
                }
                if let Some((m, y)) = also {
                    if n == m {
                        d[i] = y;
                    }
                }
                (n.clone(), t.shape.clone(), d)
            })
            .collect();
        let file = weights::Weights::write("bad-var", w.header["hparams"].clone(), &tensors);
        nn::BeatThis::from_weights(&weights::Weights::parse(&file).expect("finite values parse"))
    };
    for name in &vars {
        let model = with(name, 0, -1.0, None);
        let e = model.as_ref().err().unwrap_or_else(|| panic!("{name}: loaded"));
        assert!(e.contains("running_var") && e.contains("negative"), "{e}");
        let r = analyze_beats_with(&a, &BeatParams { tier: Tier::Neural }, model.as_ref().ok());
        assert!(r.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"), "{name}");
        let art = r.value.expect("classic result").artifact;
        assert_eq!(art["tier"], "classic", "{name}");
        assert_eq!(art["beats"], classic["beats"], "{name}");
    }
    // a variance of 0 is fine, but a huge weight over it folds to an infinity
    let v = &vars[0];
    let g = v.replace(".running_var", ".weight");
    assert!(with(v, 0, 0.0, None).is_ok());
    let e = with(v, 0, 0.0, Some((&g, f32::MAX))).err().expect("an infinite fold is refused");
    assert!(e.contains("finite"), "{e}");
}

/// Finite weights that load can still overflow on real audio: a stem batch-norm weight of
/// `f32::MAX` over a variance of 1 turns a log-mel value above 1 into an infinity and NaN logits.
/// The classic result is used, with `BEAT_NN_UNAVAILABLE`, instead of a dense beat grid
/// (SPEC-NOTES 100e).
#[test]
fn non_finite_logits_fall_back_to_classic() {
    let bytes = weights::random("tiny", TINY, 5);
    let w = weights::Weights::parse(&bytes).unwrap();
    let name = w.tensors.keys().find(|n| n.ends_with("stem.bn1d.weight")).expect("stem batch norm").clone();
    let var = name.replace(".weight", ".running_var");
    let tensors: Vec<(String, Vec<usize>, Vec<f32>)> = w
        .tensors
        .iter()
        .map(|(n, t)| {
            let mut d = t.data.clone();
            if *n == name {
                d.iter_mut().for_each(|x| *x = f32::MAX);
            }
            if *n == var {
                d.iter_mut().for_each(|x| *x = 1.0);
            }
            (n.clone(), t.shape.clone(), d)
        })
        .collect();
    let file = weights::Weights::write("overflow", w.header["hparams"].clone(), &tensors);
    let m = nn::BeatThis::from_weights(&weights::Weights::parse(&file).unwrap()).expect("finite weights load");
    let a = audio(clicks(8.0, 120.0));
    let act = nn::activations(&m, &a.pcm);
    assert!(act.beat.iter().any(|v| !v.is_finite()), "the logits overflow");
    let classic = analyze_beats(&a, &BeatParams::default()).value.unwrap().artifact;
    let r = analyze_beats_with(&a, &BeatParams { tier: Tier::Neural }, Some(&m));
    assert!(r.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"));
    let art = r.value.expect("classic result").artifact;
    assert_eq!(art["tier"], "classic");
    assert_eq!(art["beats"], classic["beats"]);
}
