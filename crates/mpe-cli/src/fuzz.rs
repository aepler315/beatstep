//! `fuzz-ingest` and `fuzz-tileset`: mutation fuzzing of the decoder entry point (spec 15
//! ING-08) and of PNGs and packages through the tileset loader (TS-09).
//!
//! Each case takes a seed file, applies 1 to 8 mutations drawn from PCG32 (so a run is
//! reproducible from its seed), and runs the target on a worker thread. So that cases get past
//! checksums: PNG cases have their chunk CRCs fixed three times in four, and half of the package
//! cases mutate the manifest as JSON (values swapped for boundary values, keys dropped, nodes
//! copied) and repack it with the seed's other files.
//! A panic or a case that runs past the time limit is a failure; the input is saved so it
//! can be replayed. Peak memory comes from `VmHWM` where `/proc` has it.

use mpe_core::pcg::Pcg32;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A single case taking this long counts as a hang.
const CASE_LIMIT: Duration = Duration::from_secs(30);
/// Peak resident memory above this counts as a blow-up (the decode cap is 2 GiB of f32).
const MEMORY_LIMIT_KIB: u64 = 3 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Audio files through `mpe_ingest::ingest_bytes`.
    Ingest,
    /// PNGs, each wrapped as the atlas of a small tileset, through `mpe_tileset::load`.
    TilesetPng,
    /// Whole `.mptiles` packages through `mpe_tileset::load`.
    TilesetPackage,
}

impl Target {
    fn name(self) -> &'static str {
        match self {
            Target::Ingest => "fuzz-ingest",
            Target::TilesetPng | Target::TilesetPackage => "fuzz-tileset",
        }
    }
}

const PNG_MANIFEST: &[u8] = br#"{"schema":"mpe.tileset/1","id":"fuzz","name":"Fuzz","license":"CC0-1.0","tile_px":16,
"atlases":[{"file":"atlas.png"}],"tiles":[{"key":"ground","role":"solid","atlas":0,"rect":[0,0,16,16]}]}"#;

fn run_case(target: Target, data: &[u8]) {
    match target {
        Target::Ingest => {
            let _ = mpe_ingest::ingest_bytes(data, None);
        }
        Target::TilesetPng => {
            let pkg = mpe_tileset::zip::write(&[("tileset.json", PNG_MANIFEST), ("atlas.png", data)], false);
            let _ = mpe_tileset::load(&pkg);
        }
        Target::TilesetPackage => {
            let _ = mpe_tileset::load(data);
        }
    }
}

pub struct Config {
    pub target: Target,
    pub seconds: u64,
    pub seed: u64,
    pub out_dir: PathBuf,
    pub seeds: Vec<PathBuf>,
}

fn mutate(rng: &mut Pcg32, base: &[u8], other: &[u8]) -> Vec<u8> {
    let mut b = base.to_vec();
    let n = 1 + rng.below(8);
    for _ in 0..n {
        if b.is_empty() {
            b.push(rng.below(256) as u8);
        }
        let len = b.len() as u32;
        let at = rng.below(len) as usize;
        match rng.below(8) {
            0 => b[at] ^= 1 << rng.below(8),
            1 => b[at] = [0x00, 0xff, 0x7f, 0x80, 0x01, 0xfe][rng.below(6) as usize],
            2 => b[at] = rng.below(256) as u8,
            3 => {
                let k = (1 + rng.below(64) as usize).min(b.len() - at);
                b.drain(at..at + k);
            }
            4 => {
                let k = (1 + rng.below(256) as usize).min(b.len() - at);
                let chunk = b[at..at + k].to_vec();
                let to = rng.below(b.len() as u32) as usize;
                b.splice(to..to, chunk);
            }
            5 => b.truncate(at.max(1)),
            6 if !other.is_empty() => {
                let from = rng.below(other.len() as u32) as usize;
                let k = (1 + rng.below(512) as usize).min(other.len() - from);
                b.splice(at..at, other[from..from + k].iter().copied());
            }
            _ => {
                // Overwrite a 32-bit field with a boundary value: sizes and counts in headers.
                let v: u32 = [0, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0x0001_0000][rng.below(6) as usize];
                for (i, byte) in v.to_be_bytes().iter().enumerate() {
                    if let Some(x) = b.get_mut(at + i) {
                        *x = *byte;
                    }
                }
            }
        }
    }
    b
}

/// Rewrites every PNG chunk CRC so the mutated data reaches the decoder proper.
fn fix_png_crcs(b: &mut [u8]) {
    let mut p = 8;
    while p + 12 <= b.len() {
        let len = u32::from_be_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]) as usize;
        let Some(end) = (p + 8).checked_add(len).filter(|&e| e + 4 <= b.len()) else { break };
        let crc = crc32fast::hash(&b[p + 4..end]);
        b[end..end + 4].copy_from_slice(&crc.to_be_bytes());
        p = end + 4;
    }
}

fn json_paths(v: &serde_json::Value, at: String, out: &mut Vec<String>) {
    out.push(at.clone());
    match v {
        serde_json::Value::Object(m) => {
            for (k, x) in m {
                json_paths(x, format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")), out);
            }
        }
        serde_json::Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                json_paths(x, format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
}

/// Mutates a package's manifest as JSON and repacks it; `None` when the seed is not a package.
fn mutate_manifest(rng: &mut Pcg32, pkg: &[u8]) -> Option<Vec<u8>> {
    use serde_json::{json, Value};
    let ar = mpe_tileset::zip::read(pkg).ok()?;
    let mut m: Value = serde_json::from_slice(ar.entries.get("tileset.json")?).ok()?;
    for _ in 0..1 + rng.below(4) {
        let mut paths = Vec::new();
        json_paths(&m, String::new(), &mut paths);
        let at = paths[rng.below(paths.len() as u32) as usize].clone();
        let donor = m.pointer(&paths[rng.below(paths.len() as u32) as usize].clone()).cloned().unwrap_or(Value::Null);
        let new = match rng.below(12) {
            0 => json!(0),
            1 => json!(-1),
            2 => json!(2147483648u64),
            3 => json!(1e308),
            4 => json!(0.5),
            5 => json!(""),
            6 => json!("../tileset.json"),
            7 => json!("x".repeat(1 + rng.below(5000) as usize)),
            8 => Value::Null,
            9 => json!([]),
            10 => json!({}),
            _ => donor,
        };
        if at.is_empty() {
            continue;
        }
        if rng.below(6) == 0 {
            // Drop the key or element.
            let (parent, last) = at.rsplit_once('/')?;
            match m.pointer_mut(parent) {
                Some(Value::Object(o)) => {
                    o.remove(&last.replace("~1", "/").replace("~0", "~"));
                }
                Some(Value::Array(a)) => {
                    if let Ok(i) = last.parse::<usize>() {
                        if i < a.len() {
                            a.remove(i);
                        }
                    }
                }
                _ => {}
            }
        } else if let Some(slot) = m.pointer_mut(&at) {
            *slot = new;
        }
    }
    let mj = serde_json::to_vec(&m).ok()?;
    let mut entries: Vec<(&str, &[u8])> = vec![("tileset.json", &mj)];
    for name in &ar.order {
        if name != "tileset.json" {
            entries.push((name, &ar.entries[name]));
        }
    }
    Some(mpe_tileset::zip::write(&entries, false))
}

fn make_case(target: Target, rng: &mut Pcg32, base: &[u8], other: &[u8]) -> Vec<u8> {
    match target {
        Target::Ingest => mutate(rng, base, other),
        Target::TilesetPng => {
            let mut b = mutate(rng, base, other);
            if rng.below(4) != 0 {
                fix_png_crcs(&mut b);
            }
            b
        }
        Target::TilesetPackage => {
            if rng.below(2) == 0 {
                if let Some(b) = mutate_manifest(rng, base) {
                    return b;
                }
            }
            mutate(rng, base, other)
        }
    }
}

fn peak_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn save(dir: &Path, case: u64, kind: &str, data: &[u8]) -> PathBuf {
    let _ = std::fs::create_dir_all(dir);
    let p = dir.join(format!("{kind}-{case}.bin"));
    let _ = std::fs::write(&p, data);
    p
}

pub fn run(cfg: Config) -> Result<(), String> {
    let seeds: Vec<(String, Vec<u8>)> = cfg
        .seeds
        .iter()
        .map(|p| std::fs::read(p).map(|b| (p.display().to_string(), b)).map_err(|e| format!("{}: {e}", p.display())))
        .collect::<Result<_, _>>()?;
    if seeds.is_empty() {
        return Err(format!("{} needs at least one seed file", cfg.target.name()));
    }
    // Panics are expected to be caught and reported here, not printed for every case.
    std::panic::set_hook(Box::new(|_| {}));

    let target = cfg.target;
    let (job_tx, job_rx) = mpsc::channel::<Vec<u8>>();
    let (res_tx, res_rx) = mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || {
        for data in job_rx {
            let r = catch_unwind(AssertUnwindSafe(|| {
                run_case(target, &data);
            }));
            let msg = r.map_err(|e| {
                e.downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".into())
            });
            if res_tx.send(msg).is_err() {
                break;
            }
        }
    });

    let mut rng = Pcg32::new(cfg.seed, 0x6d70_655f_6675_7a7a);
    let start = Instant::now();
    let deadline = Duration::from_secs(cfg.seconds);
    let mut cases = 0u64;
    let mut panics = 0u64;
    let mut slowest = Duration::ZERO;
    while start.elapsed() < deadline {
        let i = rng.below(seeds.len() as u32) as usize;
        let j = rng.below(seeds.len() as u32) as usize;
        let data = make_case(target, &mut rng, &seeds[i].1, &seeds[j].1);
        let t0 = Instant::now();
        job_tx.send(data.clone()).map_err(|_| "fuzz worker stopped".to_string())?;
        match res_rx.recv_timeout(CASE_LIMIT) {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => {
                panics += 1;
                let p = save(&cfg.out_dir, cases, "panic", &data);
                eprintln!("PANIC case {cases} (seed file {}): {msg}; input saved to {}", seeds[i].0, p.display());
            }
            Err(_) => {
                let p = save(&cfg.out_dir, cases, "hang", &data);
                return Err(format!("HANG case {cases} ran past {CASE_LIMIT:?}; input saved to {}", p.display()));
            }
        }
        slowest = slowest.max(t0.elapsed());
        cases += 1;
        if cases.is_multiple_of(1000) {
            eprintln!("{cases} cases, {panics} panics, {:.0} s", start.elapsed().as_secs_f64());
        }
    }
    let peak = peak_kib();
    println!(
        "{}: {cases} cases in {:.0} s, {panics} panics, slowest case {:.2} s, peak memory {}",
        target.name(),
        start.elapsed().as_secs_f64(),
        slowest.as_secs_f64(),
        peak.map(|k| format!("{} MiB", k / 1024)).unwrap_or_else(|| "unknown".into())
    );
    if panics > 0 {
        return Err(format!("{panics} panics; inputs in {}", cfg.out_dir.display()));
    }
    if let Some(k) = peak.filter(|&k| k > MEMORY_LIMIT_KIB) {
        return Err(format!("peak memory {} MiB is over the {} MiB limit", k / 1024, MEMORY_LIMIT_KIB / 1024));
    }
    Ok(())
}
