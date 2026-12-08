//! M0 acceptance tests that need files from the repo: CORE-02, CORE-03, CORE-04, CORE-06, DET-01..03.

use mpe_core::time::{bpm_milli, sample_to_tick, sample_to_us, tick_to_sample};
use mpe_core::{content_id, parse_decimal, round_div, selftest, Pcg32};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(rel: &str) -> Value {
    let p = root().join(rel);
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap()
}

#[test]
fn det01_to_03_spec_vectors() {
    let fails = selftest::check_detcore_vectors(&load("spec/vectors/detcore.json"));
    assert!(fails.is_empty(), "{fails:#?}");
}

#[test]
fn core02_round_div_40() {
    let v = load("corpus/vectors/core_extra.json");
    let rows = v["round_div_40"].as_array().unwrap();
    assert_eq!(rows.len(), 40);
    for r in rows {
        let (n, d, want) = (
            r[0].as_i64().unwrap(),
            r[1].as_i64().unwrap(),
            r[2].as_i64().unwrap(),
        );
        assert_eq!(
            round_div(n as i128, d as i128) as i64,
            want,
            "round_div({n}, {d})"
        );
    }
}

#[test]
fn core03_parse_decimal() {
    let v = load("corpus/vectors/core_extra.json");
    for r in v["parse_decimal_ok"].as_array().unwrap() {
        let s = r[0].as_str().unwrap();
        let (n, d) = parse_decimal(s).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (n as i64, d as i64),
            (r[1].as_i64().unwrap(), r[2].as_i64().unwrap()),
            "{s}"
        );
    }
    for s in v["parse_decimal_bad"].as_array().unwrap() {
        assert!(
            parse_decimal(s.as_str().unwrap()).is_err(),
            "should reject {s}"
        );
    }
}

#[test]
fn core06_time_conversions() {
    let v = load("corpus/vectors/core_extra.json");
    for r in v["times"]["rows"].as_array().unwrap() {
        let g = |i: usize| r[i].as_i64().unwrap();
        assert_eq!(sample_to_tick(g(0)), g(1), "sample_to_tick({})", g(0));
        assert_eq!(tick_to_sample(g(2)), g(3), "tick_to_sample({})", g(2));
        assert_eq!(sample_to_us(g(0)), g(4), "sample_to_us({})", g(0));
        assert_eq!(bpm_milli(g(5)), g(6), "bpm_milli({})", g(5));
    }
}

fn random_value(r: &mut Pcg32, depth: u32) -> Value {
    match if depth > 3 { r.below(4) } else { r.below(6) } {
        0 => Value::Null,
        1 => Value::Bool(r.below(2) == 1),
        2 => json!(r.range_i64(-1_000_000_000, 1_000_000_000) * r.range_i64(-9_000, 9_000)),
        3 => {
            let alphabet = [
                'a',
                'Z',
                '0',
                'é',
                '\u{1f600}',
                '"',
                '\\',
                '\n',
                ' ',
                '\u{ff61}',
            ];
            Value::String(
                (0..r.below(8))
                    .map(|_| alphabet[r.below(alphabet.len() as u32) as usize])
                    .collect(),
            )
        }
        4 => Value::Array(
            (0..r.below(5))
                .map(|_| random_value(r, depth + 1))
                .collect(),
        ),
        _ => {
            let mut m = Map::new();
            for i in 0..r.below(6) {
                m.insert(format!("k{}{}", r.below(50), i), random_value(r, depth + 1));
            }
            Value::Object(m)
        }
    }
}

/// Rebuild objects with keys inserted in shuffled order.
fn reorder(r: &mut Pcg32, v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            r.shuffle(&mut keys);
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), reorder(r, &m[k]));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| reorder(r, x)).collect()),
        x => x.clone(),
    }
}

fn mutate(r: &mut Pcg32, v: &mut Value) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            let keys: Vec<String> = m.keys().cloned().collect();
            let k = keys[r.below(keys.len() as u32) as usize].clone();
            if r.below(3) == 0 {
                m.insert(format!("{k}_new"), json!(1));
            } else {
                mutate(r, m.get_mut(&k).unwrap());
            }
        }
        Value::Object(m) => {
            m.insert("added".into(), json!(1));
        }
        Value::Array(a) if !a.is_empty() => {
            let i = r.below(a.len() as u32) as usize;
            mutate(r, &mut a[i]);
        }
        Value::Array(a) => a.push(Value::Null),
        Value::Number(n) => *v = json!(n.as_i64().unwrap().wrapping_add(1)),
        Value::Bool(b) => *v = Value::Bool(!*b),
        Value::String(s) => s.push('x'),
        Value::Null => *v = json!(0),
    }
}

#[test]
fn core04_content_id_properties() {
    let mut r = Pcg32::new(2026, 12);
    for case in 0..10_000 {
        let mut base = Map::new();
        base.insert("payload".into(), random_value(&mut r, 0));
        base.insert("n".into(), json!(case));
        let v = Value::Object(base);
        let id = content_id(&v).unwrap();
        let mut with = v.clone();
        with["id"] = json!(format!("sha256:{:064x}", case));
        assert_eq!(
            content_id(&with).unwrap(),
            id,
            "case {case}: id field changed the id"
        );
        assert_eq!(
            content_id(&reorder(&mut r, &v)).unwrap(),
            id,
            "case {case}: key order changed the id"
        );
        let mut m = v.clone();
        mutate(&mut r, &mut m);
        assert_ne!(m, v);
        assert_ne!(
            content_id(&m).unwrap(),
            id,
            "case {case}: mutation kept the id"
        );
    }
}

/// Fixture ids were computed by the Python reference; the Rust canonicalizer must agree.
#[test]
fn fixture_ids_match_python_reference() {
    for name in [
        "beats_click_120",
        "beats_ramp_90_150",
        "structure_ABABCB",
        "physics_default",
    ] {
        let v = load(&format!("corpus/fixtures/{name}.json"));
        assert_eq!(content_id(&v).unwrap(), v["id"].as_str().unwrap(), "{name}");
    }
}
