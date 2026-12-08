//! `mpe-cli`: native tools for tests, benchmarks and corpus work (spec 01 sec 5).

use mpe_core::selftest;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "mpe-cli <command>

commands:
  vectors <spec/vectors dir>              check the deterministic-core test vectors
  determinism-check <corpus-manifest>     print one 'kind name content_id' line per artifact
  bench-physics                           physics ticks per second on a sample level
  id <file.json>                          print the content id of a JSON artifact
  jcs <file.json>                         print the RFC 8785 canonical form of a JSON artifact
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("vectors") => cmd_vectors(args.get(1).map(PathBuf::from).unwrap_or_else(|| "spec/vectors".into())),
        Some("determinism-check") => match args.get(1) {
            Some(p) => cmd_determinism(Path::new(p)),
            None => Err("determinism-check needs a corpus manifest path".into()),
        },
        Some("bench-physics") => cmd_bench_physics(),
        Some("id") => {
            one_json(&args).and_then(|v| mpe_core::content_id(&v).map_err(|e| e.to_string())).map(|s| println!("{s}"))
        }
        Some("jcs") => one_json(&args)
            .and_then(|v| mpe_core::jcs::jcs_string(&v).map_err(|e| e.to_string()))
            .map(|s| println!("{s}")),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Fingerprints from every engine crate above core. Keep in sync with `mpe-wasm`.
fn module_lines() -> Vec<(String, String)> {
    mpe_physics::selftest::physics_lines()
}

fn cmd_bench_physics() -> Result<(), String> {
    use mpe_physics::sim::{step, Body, GridWorld, Input};
    let p = mpe_physics::default_profile();
    let g = mpe_physics::selftest::sample_grid();
    let w = GridWorld::new(&g);
    let mut r = mpe_core::Pcg32::new(1, 2);
    let inputs: Vec<Input> =
        (0..4096).map(|_| Input { left: r.below(8) == 0, right: r.below(4) != 0, jump: r.below(5) == 0 }).collect();
    let n: u64 = 50_000_000;
    let mut b = Body::new(mpe_physics::U, 0, true);
    let t0 = std::time::Instant::now();
    for i in 0..n {
        step(&mut b, &p, &w, inputs[(i & 4095) as usize]);
        if b.dead {
            b = Body::new(mpe_physics::U, 0, true);
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    println!("physics: {n} ticks in {secs:.3} s = {:.1} M ticks/s (target >= 20 native)", n as f64 / secs / 1e6);
    std::hint::black_box(b);
    Ok(())
}

fn read_json(p: &Path) -> Result<Value, String> {
    let s = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))
}

fn one_json(args: &[String]) -> Result<Value, String> {
    read_json(Path::new(args.get(1).ok_or("needs a file path")?))
}

fn cmd_vectors(dir: PathBuf) -> Result<(), String> {
    let v = read_json(&dir.join("detcore.json"))?;
    let fails = selftest::check_detcore_vectors(&v);
    if fails.is_empty() {
        println!("detcore vectors: all pass");
        Ok(())
    } else {
        for f in &fails {
            println!("FAIL {f}");
        }
        Err(format!("{} detcore vector failures", fails.len()))
    }
}

/// Manifest: `{ "items": [ { "id": "...", "kind": "fixture", "path": "relative/path.json" }, ... ] }`.
/// Paths are relative to the manifest. Later milestones add audio items that run the full pipeline.
fn cmd_determinism(manifest: &Path) -> Result<(), String> {
    let m = read_json(manifest)?;
    let base = manifest.parent().unwrap_or(Path::new("."));
    let mut fixtures = Vec::new();
    for item in m["items"].as_array().ok_or("manifest needs an 'items' array")? {
        let id = item["id"].as_str().ok_or("item needs an 'id'")?;
        let path = item["path"].as_str().ok_or("item needs a 'path'")?;
        match item["kind"].as_str() {
            Some("fixture") => fixtures.push((id.to_string(), read_json(&base.join(path))?)),
            other => return Err(format!("item {id}: unsupported kind {other:?} at this milestone")),
        }
    }
    for line in selftest::determinism_lines_with(module_lines(), &fixtures) {
        println!("{line}");
    }
    Ok(())
}
