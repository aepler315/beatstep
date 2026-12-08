//! `mpe-cli`: native tools for tests, benchmarks and corpus work (spec 01 sec 5).

mod fuzz;
mod gen;
mod nn;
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
                                          ingest + beat analysis; print the BeatArtifact;
                                          with a second path, also write the StructureArtifact;
                                          MPE_NN_WEIGHTS=<file.mpnn> uses the neural tier
  override <beats.json> <override.json>   apply analysis overrides; print the new BeatArtifact
  fingerprint <audio file> [excerpt.json] print the fingerprint artifact; optionally write the excerpt
  match <audio file> <fingerprint.json>   match a file against a fingerprint or excerpt (07 sec 6)
  share-import <file.mpshare> <audio file>
                                          import a level share for an audio file (13 sec 6.2)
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
  gen-live <live audio> <studio audio> <difficulty> <salt> [out.json]
                                          a level for a live recording that keeps the
                                          studio level's moves where the versions align (10 sec 7)
  gen-sweep <fixtures dir> <salts>        generation sweep over fixture and synthetic songs (GEN-05)
  nn-random-weights <out.mpnn> [stem head dim layers seed]
                                          write random weights shaped like Beat This (tests, timing)
  nn-activations <weights.mpnn> <audio> <out.json> [pcm.f32]
                                          dump the log-mel and the beat/downbeat logits for the
                                          parity reference (tools/nn/reference.py)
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
        Some("fingerprint") => match args.get(1) {
            Some(p) => cmd_fingerprint(p, args.get(2)),
            None => Err("fingerprint needs an audio file".into()),
        },
        Some("match") => match (args.get(1), args.get(2)) {
            (Some(a), Some(f)) => cmd_match(a, f),
            _ => Err("match needs an audio file and a fingerprint file".into()),
        },
        Some("align") => match (args.get(1), args.get(2)) {
            (Some(a), Some(b)) => cmd_align(a, b, args.get(3).map(|s| s.as_str())),
            _ => Err("align needs two audio files (and optionally recording or version)".into()),
        },
        Some("share-import") => match (args.get(1), args.get(2)) {
            (Some(s), Some(a)) => cmd_share_import(s, a),
            _ => Err("share-import needs a share file and an audio file".into()),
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
        Some("gen-live") if args.len() >= 5 => match (args[3].parse::<u8>(), args[4].parse::<u32>()) {
            (Ok(d), Ok(salt)) => cmd_gen_live(&args[1], &args[2], d, salt, args.get(5)),
            _ => Err("gen-live needs a difficulty (1 to 5) and a whole-number salt".into()),
        },
        Some("nn-random-weights") => nn::cmd_random(&args),
        Some("nn-activations") => nn::cmd_activations(&args),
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
    lines.extend(mpe_fingerprint::selftest::fingerprint_lines());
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
    // MPE_NN_WEIGHTS=<file.mpnn> selects the neural tier (05 sec 7); classic stays the default.
    let (tier, model, refused) = nn::tier_from_env();
    if let Some(w) = refused {
        eprintln!("{path}: warning: {w}");
    }
    let params = mpe_beat::BeatParams { tier };
    let r = mpe_beat::analyze_beats_with(&ing.canonical, &params, model.as_ref());
    for d in &r.diags {
        eprintln!("{path}: {} {}", d.code, d.message);
    }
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

/// The canonical audio of a file, keeping the hash of its bytes (the beat artifact's identity).
fn canonical(path: &str) -> Result<mpe_ingest::CanonicalAudio, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let ing = mpe_ingest::ingest_bytes(&bytes, Some(path));
    for d in &ing.diags {
        eprintln!("{path}: {} {}", d.code, d.message);
    }
    ing.value.map(|i| i.canonical).ok_or_else(|| format!("{path}: cannot be decoded"))
}

fn cmd_fingerprint(path: &str, excerpt_out: Option<&String>) -> Result<(), String> {
    let pcm = canonical(path)?.pcm;
    let (r, fr) = mpe_fingerprint::records(&pcm);
    if let Some(o) = excerpt_out {
        let onset = mpe_beat::frontend::analyze(&pcm).onset;
        let ex = mpe_fingerprint::excerpt(&r, fr, &onset, None);
        std::fs::write(o, serde_json::to_string(&ex).unwrap()).map_err(|e| format!("{o}: {e}"))?;
    }
    println!("{}", serde_json::to_string(&mpe_fingerprint::artifact(&r, fr, None)).unwrap());
    Ok(())
}

fn cmd_match(audio: &str, fp: &str) -> Result<(), String> {
    let pcm = canonical(audio)?.pcm;
    let print = mpe_fingerprint::Print::from_artifact(&read_json(Path::new(fp))?)?;
    let q = mpe_fingerprint::Query::new(&pcm, None);
    let m = mpe_fingerprint::match_one(&q, &print);
    for d in &m.diags {
        eprintln!("{} {}", d.code, d.message);
    }
    println!("{}", serde_json::to_string_pretty(&m.value.unwrap_or_default().to_json()).unwrap());
    Ok(())
}

/// Beats and structure artifacts for canonical audio (`path` only names it in messages).
fn analysis(
    path: &str,
    a: &mpe_ingest::CanonicalAudio,
) -> Result<(Value, Value, mpe_beat::frontend::Features), String> {
    let b = mpe_beat::analyze_beats(a, &mpe_beat::BeatParams::default());
    let b = b.value.ok_or_else(|| format!("{path}: no beats: {}", serde_json::to_string(&b.diags).unwrap()))?.artifact;
    let f = mpe_beat::frontend::analyze(&a.pcm);
    let s = mpe_structure::analyze_with_features(&f, &a.pcm, &b, &[]);
    let s = s.value.ok_or_else(|| format!("{path}: no structure: {}", serde_json::to_string(&s.diags).unwrap()))?;
    Ok((b, s, f))
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default()
}

/// `align A B [recording|version]`: the alignment artifact (08) from A to B. Without a kind,
/// a fingerprint match picks `recording` and anything else `version`.
fn cmd_align(pa: &str, pb: &str, kind: Option<&str>) -> Result<(), String> {
    let (ca, cb) = (canonical(pa)?, canonical(pb)?);
    let (ba, sa, fa) = analysis(pa, &ca)?;
    let (xa, xb) = (&ca.pcm, &cb.pcm);
    let rec = match kind {
        Some("recording") => true,
        Some("version") => false,
        Some(k) => return Err(format!("unknown alignment kind {k}: use recording or version")),
        None => {
            let print = mpe_fingerprint::Print {
                records: mpe_fingerprint::records(xa).0,
                frames: mpe_fingerprint::records(xa).1,
                ..Default::default()
            };
            let m = mpe_fingerprint::match_one(&mpe_fingerprint::Query::new(xb, None), &print);
            m.value.is_some_and(|m| m.matched)
        }
    };
    let (bb, sb, fb) = analysis(pb, &cb)?;
    let out = if rec {
        mpe_align::align_recording(xa, &ints(&ba["beats"]), xb)
    } else {
        let side_a = mpe_align::Side::from_artifacts(&ba, &sa)?;
        let side_b = mpe_align::Side::from_artifacts(&bb, &sb)?;
        let va = mpe_fingerprint::version::features(&fa, xa, &ints(&ba["beats"]), &ints(&ba["downbeats"]));
        let vb = mpe_fingerprint::version::features(&fb, xb, &ints(&bb["beats"]), &ints(&bb["downbeats"]));
        mpe_align::align_version(&side_a, &va, &side_b, &vb)
    };
    for d in &out.diags {
        eprintln!("{} {}", d.code, d.message);
    }
    let al = out.value.ok_or("no alignment")?;
    let art = al.to_artifact(ba["id"].as_str().unwrap_or(""), bb["id"].as_str().unwrap_or(""), &out.diags);
    println!("{}", serde_json::to_string_pretty(&art).unwrap());
    Ok(())
}

/// `gen-live LIVE STUDIO D SALT [out]`: generates the studio level, aligns the live recording
/// to it as a version (08) and generates the live level with the transfer (10 sec 7). Without
/// a usable alignment it says so and writes the plain live level.
fn cmd_gen_live(pl: &str, ps: &str, d: u8, salt: u32, out: Option<&String>) -> Result<(), String> {
    use mpe_gen::{GenInput, GenParams, TileRules, Transfer};
    let (cl, cs) = (canonical(pl)?, canonical(ps)?);
    let (bl, sl, fl) = analysis(pl, &cl)?;
    let (bs, ss, fs) = analysis(ps, &cs)?;
    let (xl, xs) = (&cl.pcm, &cs.pcm);
    let p = mpe_physics::default_profile();
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let params = GenParams::with(d, salt);
    let id = |v: &Value| v["id"].as_str().unwrap_or("").to_string();
    let gen = |b: &Value, s: &Value, tr: Option<&Transfer>| {
        let (bid, sid) = (id(b), id(s));
        mpe_gen::generate(&GenInput {
            beats: b,
            beats_id: &bid,
            structure: s,
            structure_id: &sid,
            override_id: None,
            physics: &p,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
            transfer: tr,
        })
    };
    let studio = gen(&bs, &ss, None);
    let studio =
        studio.value.ok_or_else(|| format!("{ps}: no level: {}", serde_json::to_string(&studio.diags).unwrap()))?;
    let side_l = mpe_align::Side::from_artifacts(&bl, &sl)?;
    let side_s = mpe_align::Side::from_artifacts(&bs, &ss)?;
    let vl = mpe_fingerprint::version::features(&fl, xl, &ints(&bl["beats"]), &ints(&bl["downbeats"]));
    let vs = mpe_fingerprint::version::features(&fs, xs, &ints(&bs["beats"]), &ints(&bs["downbeats"]));
    let al = mpe_align::align_version(&side_l, &vl, &side_s, &vs);
    for dg in &al.diags {
        eprintln!("{} {}", dg.code, dg.message);
    }
    let weak = al.diags.iter().any(|dg| dg.code == "ALN_WEAK");
    let art = al.value.map(|a| a.to_artifact(&id(&bl), &id(&bs), &al.diags));
    let key = studio.level["level_key"].as_str().unwrap_or("").to_string();
    let r = match &art {
        Some(art) => {
            if weak {
                eprintln!("warning: the versions align weakly, so the transfer may follow the studio level loosely");
            }
            let tr = Transfer {
                alignment: art,
                alignment_id: art["id"].as_str().unwrap_or(""),
                reference_level_key: &key,
                reference_plan: &studio.plan,
                reference_structure: &ss,
            };
            gen(&bl, &sl, Some(&tr))
        }
        None => {
            eprintln!("warning: no alignment, so this is the plain live level");
            gen(&bl, &sl, None)
        }
    };
    for dg in &r.diags {
        eprintln!("{} {}", dg.code, dg.message);
    }
    let o = r.value.ok_or("no level")?;
    let text =
        serde_json::to_string(&serde_json::json!({"level": o.level, "report": o.report, "alignment": art})).unwrap();
    match out {
        Some(path) => std::fs::write(path, text).map_err(|e| format!("{path}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

fn cmd_share_import(share: &str, audio: &str) -> Result<(), String> {
    let bytes = std::fs::read(share).map_err(|e| format!("{share}: {e}"))?;
    let pcm = canonical(audio)?.pcm;
    let r = mpe_share::import(&bytes, &pcm);
    for d in &r.diags {
        eprintln!("{} {}", d.code, d.message);
    }
    let i = r.value.ok_or("the share cannot be imported")?;
    let key = i.level.as_ref().map(|o| o.level["level_key"].clone()).unwrap_or(Value::Null);
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "level_key": key, "map": i.map.to_json(), "options": i.options,
            "match": i.matched.map(|m| m.to_json()),
        }))
        .unwrap()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 s of a 120 BPM click track (accented downbeats over a quiet chord), 16-bit mono WAV.
    fn click_wav() -> Vec<u8> {
        let sr = 22_050usize;
        let n = 30 * sr;
        let mut x = vec![0.0f32; n];
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f32 / sr as f32;
            let k = i % (sr / 2);
            let env = mpe_core::dmath::expf(-(k as f32) / 600.0);
            let accent = if (i / (sr / 2)).is_multiple_of(4) { 0.8 } else { 0.4 };
            let sin = |f: f32| mpe_core::dmath::sinf(std::f32::consts::TAU * f * t);
            *v = 0.05 * sin(220.0) + accent * env * sin(1_000.0);
        }
        let mut b = Vec::with_capacity(44 + 2 * n);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + 2 * n as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&(sr as u32).to_le_bytes());
        b.extend_from_slice(&(2 * sr as u32).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(2 * n as u32).to_le_bytes());
        for v in x {
            b.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
        }
        b
    }

    /// The same bytes under two names give the same beat artifact (its id feeds the level's
    /// keys and seeds), carrying the hash of the file's bytes as ingest computes it.
    #[test]
    fn analysis_identity_follows_file_bytes_not_name() {
        let dir = std::env::temp_dir().join(format!("mpe-cli-analysis-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = click_wav();
        let (p1, p2) = (dir.join("song.wav"), dir.join("renamed copy.wav"));
        std::fs::write(&p1, &bytes).unwrap();
        std::fs::write(&p2, &bytes).unwrap();
        let (c1, c2) = (canonical(p1.to_str().unwrap()).unwrap(), canonical(p2.to_str().unwrap()).unwrap());
        let want = mpe_ingest::ingest_bytes(&bytes, None).value.unwrap().canonical.file_sha256;
        assert_eq!(c1.file_sha256, want);
        assert_eq!(c2.file_sha256, want);
        let (b1, _, _) = analysis("song.wav", &c1).unwrap();
        let (b2, _, _) = analysis("renamed copy.wav", &c2).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(b1["audio"]["file_sha256"], want.as_str());
        assert_eq!(b1["id"], b2["id"]);
    }

    /// BEAT-11: weights that cannot be loaded are refused with a warning, and `analyze` still
    /// gives the classic result with `BEAT_NN_UNAVAILABLE` instead of failing.
    #[test]
    fn unloadable_weights_fall_back_to_the_classic_result() {
        let dir = std::env::temp_dir().join(format!("mpe-cli-nn-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("cut.mpnn");
        std::fs::write(&junk, b"MPNN\x01\x00\x00\x00").unwrap();
        let missing = dir.join("missing.mpnn");
        let a = mpe_ingest::ingest_bytes(&click_wav(), None).value.unwrap().canonical;
        let classic = mpe_beat::analyze_beats(&a, &mpe_beat::BeatParams { tier: mpe_beat::Tier::Classic });
        let want = serde_json::to_value(&classic.value.unwrap().artifact).unwrap();
        for p in [&junk, &missing] {
            let (tier, model, refused) = nn::tier_for(Some(p.to_str().unwrap()));
            assert_eq!(tier, mpe_beat::Tier::Neural);
            assert!(model.is_none());
            assert!(refused.is_some_and(|w| w.contains("refused")), "{p:?}");
            let r = mpe_beat::analyze_beats_with(&a, &mpe_beat::BeatParams { tier }, model.as_ref());
            assert!(r.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"), "{p:?}");
            let got = serde_json::to_value(&r.value.expect("classic result").artifact).unwrap();
            assert_eq!(got["tier"], "classic");
            for k in ["beats", "downbeats", "onsets", "tempo_bpm_milli"] {
                assert_eq!(got[k], want[k], "{k}");
            }
        }
        assert_eq!(nn::tier_for(None).0, mpe_beat::Tier::Classic);
        assert_eq!(nn::tier_for(Some("")).0, mpe_beat::Tier::Classic);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A weights file with a zero-height convolution kernel parses, but used to load and then
    /// panic on the first non-silent audio; it is now refused at load, with the classic result.
    #[test]
    fn zero_sized_kernels_are_refused_with_the_classic_fallback() {
        let shape = mpe_beat::nn::weights::Shape { stem_dim: 16, head_dim: 16, transformer_dim: 64, n_layers: 1 };
        let w = mpe_beat::nn::Weights::parse(&mpe_beat::nn::weights::random("tiny", shape, 1)).unwrap();
        let tensors: Vec<(String, Vec<usize>, Vec<f32>)> = w
            .tensors
            .iter()
            .map(|(n, t)| match n.as_str() {
                "frontend.stem.conv2d.weight" => (n.clone(), vec![16, 1, 0, 3], Vec::new()),
                _ => (n.clone(), t.shape.clone(), t.data.clone()),
            })
            .collect();
        let bytes = mpe_beat::nn::Weights::write("zero kernel", w.header["hparams"].clone(), &tensors);
        assert!(mpe_beat::nn::Weights::parse(&bytes).is_ok(), "the file itself parses");
        let dir = std::env::temp_dir().join(format!("mpe-cli-nn-zero-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("zero.mpnn");
        std::fs::write(&p, &bytes).unwrap();
        let (tier, model, refused) = nn::tier_for(Some(p.to_str().unwrap()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(model.is_none());
        assert!(refused.is_some_and(|w| w.contains("kernel shape")));
        let a = mpe_ingest::ingest_bytes(&click_wav(), None).value.unwrap().canonical;
        let r = mpe_beat::analyze_beats_with(&a, &mpe_beat::BeatParams { tier }, model.as_ref());
        assert!(r.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"));
        assert_eq!(r.value.expect("classic result").artifact["tier"], "classic");
    }

    /// An unpinned file whose stem takes two input channels (`[16, 2, 4, 3]`, with matching
    /// data) used to load and then index past the one-channel spectrogram on the first
    /// non-silent audio, ending `analyze`; it is now refused at load, with the classic result.
    #[test]
    fn mismatched_stem_channels_are_refused_with_the_classic_fallback() {
        let shape = mpe_beat::nn::weights::Shape { stem_dim: 16, head_dim: 16, transformer_dim: 64, n_layers: 1 };
        let w = mpe_beat::nn::Weights::parse(&mpe_beat::nn::weights::random("tiny", shape, 1)).unwrap();
        let tensors: Vec<(String, Vec<usize>, Vec<f32>)> = w
            .tensors
            .iter()
            .map(|(n, t)| match n.as_str() {
                "frontend.stem.conv2d.weight" => (n.clone(), vec![16, 2, 4, 3], vec![0.1; 16 * 2 * 4 * 3]),
                _ => (n.clone(), t.shape.clone(), t.data.clone()),
            })
            .collect();
        let bytes = mpe_beat::nn::Weights::write("two-channel stem", w.header["hparams"].clone(), &tensors);
        assert!(mpe_beat::nn::Weights::parse(&bytes).is_ok(), "the file itself parses");
        let dir = std::env::temp_dir().join(format!("mpe-cli-nn-stem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("stem.mpnn");
        std::fs::write(&p, &bytes).unwrap();
        let (tier, model, refused) = nn::tier_for(Some(p.to_str().unwrap()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(model.is_none());
        assert!(refused.is_some_and(|w| w.contains("input channels")));
        let a = mpe_ingest::ingest_bytes(&click_wav(), None).value.unwrap().canonical;
        let classic = mpe_beat::analyze_beats(&a, &mpe_beat::BeatParams { tier: mpe_beat::Tier::Classic });
        let want = serde_json::to_value(&classic.value.unwrap().artifact).unwrap();
        let r = mpe_beat::analyze_beats_with(&a, &mpe_beat::BeatParams { tier }, model.as_ref());
        assert!(r.diags.iter().any(|d| d.code == "BEAT_NN_UNAVAILABLE"));
        let got = serde_json::to_value(&r.value.expect("classic result").artifact).unwrap();
        assert_eq!(got["tier"], "classic");
        for k in ["beats", "downbeats", "onsets", "tempo_bpm_milli"] {
            assert_eq!(got[k], want[k], "{k}");
        }
    }
}
