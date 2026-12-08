//! `gen` and `gen-sweep` commands (spec 10, 14 sec 5.7).

use mpe_gen::synth::{synth_beats, synth_structure};
use mpe_gen::{GenInput, GenParams, TileRules};
use mpe_physics::PhysicsProfile;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

fn read_json(p: &Path) -> Result<Value, String> {
    let s = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))
}

fn run(
    beats: &Value,
    st: &Value,
    p: &PhysicsProfile,
    rules: &TileRules,
    params: &GenParams,
) -> Result<mpe_gen::GenOutput, String> {
    let bid = beats["id"].as_str().map(String::from).unwrap_or_else(|| mpe_core::content_id(beats).unwrap_or_default());
    let sid = st["id"].as_str().map(String::from).unwrap_or_else(|| mpe_core::content_id(st).unwrap_or_default());
    let pid = p.id();
    let out = mpe_gen::generate(&GenInput {
        beats,
        beats_id: &bid,
        structure: st,
        structure_id: &sid,
        override_id: None,
        physics: p,
        physics_id: &pid,
        rules,
        params,
        check_softlocks: true,
        transfer: None,
    });
    out.value.ok_or_else(|| serde_json::to_string(&out.diags).unwrap())
}

/// `gen <beats.json> <structure.json> <physics.json> <difficulty> <salt> [out.json]`
pub fn cmd_gen(args: &[String]) -> Result<(), String> {
    if args.len() < 6 {
        return Err("gen needs beats, structure and physics files, a difficulty and a salt".into());
    }
    let beats = read_json(Path::new(&args[1]))?;
    let st = read_json(Path::new(&args[2]))?;
    let p = PhysicsProfile::from_artifact(&read_json(Path::new(&args[3]))?)?;
    let d: u8 = args[4].parse().map_err(|_| "difficulty must be 1 to 5")?;
    let salt: u32 = args[5].parse().map_err(|_| "salt must be a whole number")?;
    let rules = TileRules::default_for(&p.id());
    let t = std::time::Instant::now();
    let o = run(&beats, &st, &p, &rules, &GenParams::with(d, salt))?;
    eprintln!(
        "{} actions, width {}, verified {}, {:.0} ms",
        o.level["actions"].as_array().map_or(0, |a| a.len()),
        o.level["grid"]["width"],
        o.report["passed"],
        t.elapsed().as_secs_f64() * 1000.0
    );
    let text = serde_json::to_string(&json!({"level": o.level, "report": o.report})).unwrap();
    match args.get(6) {
        Some(out) => std::fs::write(out, text).map_err(|e| format!("{out}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

/// `gen-sweep <fixtures dir> <salts>`: every fixture song and a set of synthetic songs ×
/// difficulties 1–5 × salts. Prints one summary line per difficulty and fails on any
/// unverified level (GEN-05, GEN-06).
pub fn cmd_gen_sweep(args: &[String]) -> Result<(), String> {
    if args.len() < 3 {
        return Err("gen-sweep needs the fixtures directory and a salt count".into());
    }
    let dir = Path::new(&args[1]);
    let salts: u32 = args[2].parse().map_err(|_| "salt count must be a whole number")?;
    let p = PhysicsProfile::from_artifact(&read_json(&dir.join("physics_default.json"))?)?;
    let rules = TileRules::default_for(&p.id());
    let mut songs: Vec<(String, Value, Value)> = vec![(
        "click120".into(),
        read_json(&dir.join("beats_click_120.json"))?,
        read_json(&dir.join("structure_ABABCB.json"))?,
    )];
    let ramp = read_json(&dir.join("beats_ramp_90_150.json"))?;
    let n = ramp["beats"].as_array().map_or(0, |a| a.len());
    songs.push(("ramp90_150".into(), ramp, synth_structure(n, "ABACAB", 2, &[])));
    for (i, bpm) in [72, 90, 100, 110, 128, 140, 150, 160, 174, 190].iter().enumerate() {
        let labels = ["ABAB", "AABBA", "ABCAB", "ABABCB", "AAB"][i % 5];
        let n = 96 + 32 * (i % 3);
        let free: Vec<(usize, usize)> = if i % 4 == 3 { vec![(40, 52)] } else { vec![] };
        songs.push((
            format!("synth{bpm}"),
            synth_beats(*bpm, n, *bpm as u64, &free),
            synth_structure(n, labels, 2, &[]),
        ));
    }
    let mut bad = Vec::new();
    let mut total = 0;
    for d in 1..=5u8 {
        let (mut runs, mut sections, mut fallback, mut flat, mut actions) = (0, 0, 0, 0, 0);
        let mut verbs: BTreeMap<String, usize> = BTreeMap::new();
        let t = std::time::Instant::now();
        for (name, b, s) in &songs {
            for salt in 0..salts {
                let o = run(b, s, &p, &rules, &GenParams::with(d, salt))?;
                runs += 1;
                sections += o.plan.sections.len();
                let codes: Vec<&str> =
                    o.level["diagnostics"].as_array().unwrap().iter().filter_map(|x| x["code"].as_str()).collect();
                fallback += codes.iter().filter(|c| **c == "GEN_FALLBACK").count();
                for a in o.level["actions"].as_array().unwrap() {
                    actions += 1;
                    let v = a["verb"].as_str().unwrap_or("?").to_string();
                    flat += usize::from(v == "flat");
                    *verbs.entry(v).or_insert(0) += 1;
                }
                if o.report["passed"] != true || o.report["softlock_free"] != true || codes.contains(&"GEN_UNVERIFIED")
                {
                    bad.push(format!("{name} d{d} salt {salt}: {}", o.report["failures"]));
                }
            }
        }
        total += runs;
        println!(
            "d{d}: {runs} levels, {:.0} ms each; fallback sections {fallback}/{sections}; flat jumps {flat}/{actions}; verbs {verbs:?}",
            t.elapsed().as_secs_f64() * 1000.0 / runs as f64
        );
    }
    println!("{total} levels, {} not verified", bad.len());
    for b in &bad {
        println!("FAIL {b}");
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!("{} levels failed verification", bad.len()))
    }
}
