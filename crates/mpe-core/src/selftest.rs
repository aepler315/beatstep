//! Self-checks shared by the native CLI and the wasm build, so both run exactly the same code.
//!
//! `determinism_lines` produces `kind content_id` lines whose values must be identical on every
//! target (spec 04 sec 7). `check_detcore_vectors` compares against `spec/vectors/detcore.json`.

use crate::dmath;
use crate::grid::Grid;
use crate::time::{bpm_milli, sample_to_tick, sample_to_us, tick_to_sample};
use crate::{content_id, derive_seed, jcs, round_div, Pcg32};
use serde_json::{json, Value};

fn hash_f64s(xs: &[f64]) -> String {
    let mut bytes = Vec::with_capacity(xs.len() * 8);
    for x in xs {
        bytes.extend_from_slice(&x.to_bits().to_le_bytes());
    }
    format!("sha256:{}", crate::sha256_hex(&bytes))
}

fn hash_f32s(xs: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(xs.len() * 4);
    for x in xs {
        bytes.extend_from_slice(&x.to_bits().to_le_bytes());
    }
    format!("sha256:{}", crate::sha256_hex(&bytes))
}

/// Bit-level fingerprints of the core primitives. Any cross-target difference shows up here.
pub fn core_lines() -> Vec<(String, String)> {
    let mut out = Vec::new();

    // PCG32 stream.
    let mut r = Pcg32::new(42, 54);
    let stream: Vec<u32> = (0..100_000).map(|_| r.next_u32()).collect();
    out.push((
        "core.pcg32_100k".into(),
        content_id(&json!(stream)).unwrap(),
    ));

    // dmath sweep over a fixed grid of inputs, f64 and f32.
    let xs: Vec<f64> = (0..20_000)
        .map(|i| (i as f64 - 10_000.0) * 0.001_37)
        .collect();
    let mut f64s = Vec::new();
    for &x in &xs {
        f64s.push(dmath::sin(x));
        f64s.push(dmath::cos(x));
        f64s.push(dmath::exp(x * 0.05));
        f64s.push(dmath::ln(x.abs() + 1e-9));
        f64s.push(dmath::log10(x.abs() + 1.0));
        f64s.push(dmath::pow(x.abs() + 0.5, 0.37));
        f64s.push(dmath::atan2(x, 1.3));
        f64s.push(dmath::sqrt(x.abs()));
        f64s.push(dmath::round_half_even(x * 3.0));
    }
    out.push(("core.dmath_f64".into(), hash_f64s(&f64s)));
    let mut f32s = Vec::new();
    for &x in &xs {
        let x = x as f32;
        f32s.push(dmath::sinf(x));
        f32s.push(dmath::cosf(x));
        f32s.push(dmath::expf(x * 0.05));
        f32s.push(dmath::lnf(x.abs() + 1e-6));
        f32s.push(dmath::powf(x.abs() + 0.5, 0.37));
        f32s.push(dmath::sqrtf(x.abs()));
    }
    let f32_sum = dmath::pairwise_sum(&f32s);
    f32s.push(f32_sum);
    out.push(("core.dmath_f32".into(), hash_f32s(&f32s)));

    // Time conversions over a wide range.
    let mut t = Vec::new();
    let mut r = Pcg32::new(3, 9);
    for i in 0..5_000i64 {
        let s = i * 4_409 + r.below(1_000_000) as i64;
        t.push(json!([
            s,
            sample_to_tick(s),
            tick_to_sample(s / 50),
            sample_to_us(s),
            bpm_milli(s % 50_000 + 1)
        ]));
    }
    out.push(("core.time".into(), content_id(&Value::Array(t)).unwrap()));

    // round_div and seeds.
    let rd: Vec<i64> = (-500i64..500)
        .map(|n| round_div(n as i128 * 7919, 37) as i64)
        .collect();
    out.push(("core.round_div".into(), content_id(&json!(rd)).unwrap()));
    let seeds: Vec<Value> = (0..64u32)
        .map(|i| {
            let (a, b) = derive_seed(&crate::sha256_hex(b"example level key"), "gen/geometry", i);
            json!([a.to_string(), b.to_string()])
        })
        .collect();
    out.push((
        "core.derive_seed".into(),
        content_id(&Value::Array(seeds)).unwrap(),
    ));

    // Grid RLE.
    let mut g = Grid::new(997, 61, -5);
    let mut r = Pcg32::new(11, 13);
    let mut code = 0u8;
    for c in g.cells.iter_mut() {
        if r.below(40) == 0 {
            code = r.below(4) as u8;
        }
        *c = code;
    }
    out.push((
        "core.grid_rle".into(),
        format!("sha256:{}", crate::sha256_hex(g.encode_rle().as_bytes())),
    ));
    out
}

/// Determinism lines: core fingerprints, then one line per input artifact (`name content_id`).
pub fn determinism_lines(fixtures: &[(String, Value)]) -> Vec<String> {
    let mut lines: Vec<String> = core_lines()
        .into_iter()
        .map(|(k, v)| format!("core {k} {v}"))
        .collect();
    let mut f: Vec<&(String, Value)> = fixtures.iter().collect();
    f.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, v) in f {
        let id = match content_id(v) {
            Ok(id) => id,
            Err(e) => format!("ERROR:{e}"),
        };
        lines.push(format!("fixture {name} {id}"));
    }
    lines
}

/// Compare against `vectors/detcore.json`. Returns a list of failure messages (empty = pass).
pub fn check_detcore_vectors(v: &Value) -> Vec<String> {
    let mut fails = Vec::new();
    let mut check = |name: &str, got: Value, want: &Value| {
        if &got != want {
            fails.push(format!("{name}: got {got}, want {want}"));
        }
    };
    let mut r = Pcg32::new(42, 54);
    check(
        "pcg32_seed_42_54_first6",
        json!((0..6).map(|_| r.next_u32()).collect::<Vec<_>>()),
        &v["pcg32_seed_42_54_first6"],
    );
    let mut r = Pcg32::new(42, 54);
    check(
        "pcg32_seed_42_54_below10_x10",
        json!((0..10).map(|_| r.below(10)).collect::<Vec<_>>()),
        &v["pcg32_seed_42_54_below10_x10"],
    );
    let mut r = Pcg32::new(7, 11);
    check(
        "pcg32_seed_7_11_weighted_1_0_3_6_x10",
        json!((0..10)
            .map(|_| r.weighted(&[1, 0, 3, 6]))
            .collect::<Vec<_>>()),
        &v["pcg32_seed_7_11_weighted_1_0_3_6_x10"],
    );
    let mut r = Pcg32::new(1, 1);
    let mut items: Vec<u32> = (0..10).collect();
    r.shuffle(&mut items);
    check(
        "pcg32_seed_1_1_shuffle_0to9",
        json!(items),
        &v["pcg32_seed_1_1_shuffle_0to9"],
    );

    let ds = &v["derive_seed"];
    let key = ds["level_key_hex"].as_str().unwrap_or("");
    let domain = ds["domain"].as_str().unwrap_or("");
    let got: Vec<Value> = (0..3)
        .map(|i| {
            let (a, b) = derive_seed(key, domain, i);
            json!([a, b])
        })
        .collect();
    // The vector stores 64-bit seeds as raw JSON numbers (> 2^53); compare as u64.
    let want: Vec<Value> = ds["results_index_0_1_2"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    check("derive_seed", Value::Array(got), &Value::Array(want));

    let obj = json!({"b": [3, 1, 2], "a": {"z": true, "y": null}, "é": "x", "A": -5});
    check(
        "jcs_utf8",
        json!(String::from_utf8(jcs(&obj).unwrap()).unwrap()),
        &v["jcs_utf8"],
    );
    check(
        "content_id",
        json!(content_id(&obj).unwrap()),
        &v["content_id"],
    );
    if let Some(arr) = v["sample_to_tick"].as_array() {
        for pair in arr {
            let s = pair[0].as_i64().unwrap();
            check(
                &format!("sample_to_tick({s})"),
                json!([s, sample_to_tick(s)]),
                pair,
            );
        }
    } else {
        check("sample_to_tick", Value::Null, &json!("present"));
    }
    if let Some(arr) = v["round_div"].as_array() {
        for t in arr {
            let (n, d) = (t[0].as_i64().unwrap(), t[1].as_i64().unwrap());
            check(
                &format!("round_div({n},{d})"),
                json!([n, d, round_div(n as i128, d as i128) as i64]),
                t,
            );
        }
    } else {
        check("round_div", Value::Null, &json!("present"));
    }
    fails
}
