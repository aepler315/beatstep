//! `mpe-cli`: native tools for tests, benchmarks and corpus work (spec 01 sec 5).

mod fuzz;
mod gen;
mod tiles;

use mpe_core::selftest;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "mpe-cli <command>

commands:
  vectors <spec/vectors dir>              check the deterministic-core test vectors
  determinism-check <corpus-manifest>     print one 'kind name content_id' line per artifact
  bench-physics                           physics ticks per second on a sample level
  ingest <audio file>                     decode to canonical PCM; print AudioMeta and PCM hashes
  analyze <audio file> [out.json] [structure.json]
                                          ingest + classic beat analysis; print the BeatArtifact;
                                          with a second path, also write the StructureArtifact
  override <beats.json> <override.json>   apply analysis overrides; print the new BeatArtifact
  fuzz-ingest <seconds> <seed> <out dir> <files...>
                                          mutate the files and fuzz the decoder (ING-08)
  fuzz-tileset <seconds> <seed> <out dir> <pngs...>
                                          mutate PNGs and fuzz them through the tileset loader (TS-09)
  fuzz-tileset-package <seconds> <seed> <out dir> <packages...>
                                          mutate whole .mptiles packages through the loader
  pack-tileset <dir> <out.mptiles>        package a tileset folder (deterministic)
  tileset <file.mptiles>                  load a tileset and print its report (spec 11)
  skin <level.json> <file.mptiles> [out]  skin a generated level with a tileset (10 sec 10)
  gen <beats> <structure> <physics> <difficulty> <salt> [out.json]
                                          generate and verify a level (spec 10)
  gen-sweep <fixtures dir> <salts>        generation sweep over fixture and synthetic songs (GEN-05)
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
        Some("analyze") => match args.get(1) {
            Some(p) => cmd_analyze(p, args.get(2), args.get(3)),
            None => Err("analyze needs an audio file".into()),
        },
        Some("override") => match (args.get(1), args.get(2)) {
            (Some(b), Some(o)) => read_json(Path::new(b)).and_then(|bv| {
                read_json(Path::new(o)).map(|ov| {
                    let r = mpe_beat::overrides::apply(&bv, &ov);
                    println!("{}", serde_json::to_string_pretty(&r.value.unwrap_or(Value::Null)).unwrap())
                })
            }),
            _ => Err("override needs a beats file and an override file".into()),
        },
        Some("ingest") => match args.get(1) {
            Some(p) => std::fs::read(p).map_err(|e| format!("{p}: {e}")).map(|b| {
                println!("{}", serde_json::to_string_pretty(&mpe_ingest::ingest_report(&b, Some(p))).unwrap())
            }),
            None => Err("ingest needs an audio file".into()),
        },
        Some(cmd @ ("fuzz-ingest" | "fuzz-tileset" | "fuzz-tileset-package")) if args.len() >= 5 => {
            match (args[1].parse(), args[2].parse()) {
                (Ok(seconds), Ok(seed)) => fuzz::run(fuzz::Config {
                    target: match cmd {
                        "fuzz-ingest" => fuzz::Target::Ingest,
                        "fuzz-tileset" => fuzz::Target::TilesetPng,
                        _ => fuzz::Target::TilesetPackage,
                    },
                    seconds,
                    seed,
                    out_dir: PathBuf::from(&args[3]),
                    seeds: args[4..].iter().map(PathBuf::from).collect(),
                }),
                _ => Err(format!("{cmd} needs whole numbers for seconds and seed")),
            }
        }
        Some("gen") => gen::cmd_gen(&args),
        Some("pack-tileset") => tiles::cmd_pack(&args),
        Some("tileset") => tiles::cmd_tileset(&args),
        Some("skin") => tiles::cmd_skin(&args),
        Some("gen-sweep") => gen::cmd_gen_sweep(&args),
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
    let mut lines = mpe_physics::selftest::physics_lines();
    lines.extend(mpe_structure::selftest::structure_lines());
    lines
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

/// Manifest: `{ "items": [ { "id": "...", "kind": "fixture" | "audio", "path": "relative/path",
/// "sha256": "..." (audio, optional) }, ... ] }`. Paths are relative to the manifest. Fixture
/// lines come first, then three lines per audio item (meta id, canonical PCM hash, beats id).
fn cmd_determinism(manifest: &Path) -> Result<(), String> {
    let m = read_json(manifest)?;
    let base = manifest.parent().unwrap_or(Path::new("."));
    let mut fixtures = Vec::new();
    let mut audio = Vec::new();
    let mut tilesets = Vec::new();
    for item in m["items"].as_array().ok_or("manifest needs an 'items' array")? {
        let id = item["id"].as_str().ok_or("item needs an 'id'")?;
        let path = item["path"].as_str().ok_or("item needs a 'path'")?;
        match item["kind"].as_str() {
            Some("fixture") => fixtures.push((id.to_string(), read_json(&base.join(path))?)),
            Some("audio") => {
                let full = base.join(path);
                let bytes = std::fs::read(&full).map_err(|e| {
                    format!(
                        "{}: {e} (generate gen/ with: python3 corpus/scripts/pulse.py corpus/gen --set determinism)",
                        full.display()
                    )
                })?;
                if let Some(want) = item["sha256"].as_str() {
                    let got = mpe_core::sha256_hex(&bytes);
                    if got != want {
                        return Err(format!("{}: sha256 {got}, manifest says {want}", full.display()));
                    }
                }
                audio.push((id.to_string(), bytes));
            }
            Some("tileset") => {
                let full = base.join(path);
                let bytes = std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))?;
                if let Some(want) = item["sha256"].as_str() {
                    let got = mpe_core::sha256_hex(&bytes);
                    if got != want {
                        return Err(format!("{}: sha256 {got}, manifest says {want}", full.display()));
                    }
                }
                tilesets.push((id.to_string(), bytes));
            }
            other => return Err(format!("item {id}: unsupported kind {other:?}")),
        }
    }
    let mut lines = module_lines();
    lines.extend(mpe_gen::selftest::gen_lines(&fixtures));
    lines.extend(mpe_score::selftest::score_lines(&fixtures));
    for line in selftest::determinism_lines_with(lines, &fixtures) {
        println!("{line}");
    }
    for (id, bytes) in &audio {
        for line in mpe_structure::selftest::audio_lines(id, bytes) {
            println!("{line}");
        }
    }
    for (id, bytes) in &tilesets {
        for line in mpe_tileset::selftest::tileset_lines(id, bytes, &fixtures) {
            println!("{line}");
        }
    }
    Ok(())
}

fn cmd_analyze(path: &str, out: Option<&String>, st_out: Option<&String>) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let t0 = std::time::Instant::now();
    let ing = mpe_ingest::ingest_bytes(&bytes, Some(path));
    let t1 = t0.elapsed().as_secs_f64();
    let Some(ing) = ing.value else {
        return Err(format!("{path}: {}", serde_json::to_string(&ing.diags).unwrap()));
    };
    let r = mpe_beat::analyze_beats(&ing.canonical, &mpe_beat::BeatParams::default());
    let t2 = t0.elapsed().as_secs_f64() - t1;
    let a = r.value.ok_or_else(|| format!("{path}: {}", serde_json::to_string(&r.diags).unwrap()))?;
    eprintln!("{path}: decode {t1:.2} s, beats {t2:.2} s, tuning {:.1} cents", a.tuning_cents);
    if let Some(so) = st_out {
        let t3 = std::time::Instant::now();
        let s = mpe_structure::analyze_structure(&ing.canonical, &a.artifact, &[]);
        for d in &s.diags {
            eprintln!("{path}: {} {}", d.code, d.message);
        }
        let st = s.value.ok_or_else(|| format!("{path}: {}", serde_json::to_string(&s.diags).unwrap()))?;
        eprintln!("{path}: structure {:.2} s", t3.elapsed().as_secs_f64());
        std::fs::write(so, serde_json::to_string(&st).unwrap()).map_err(|e| format!("{so}: {e}"))?;
    }
    let text = serde_json::to_string(&a.artifact).unwrap();
    match out {
        Some(o) => std::fs::write(o, text).map_err(|e| format!("{o}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}
