//! `fuzz-ingest`: mutation fuzzing of the decoder entry point (spec 15 ING-08).
//!
//! Each case takes a seed file, applies 1 to 8 mutations drawn from PCG32 (so a run is
//! reproducible from its seed), and calls `mpe_ingest::ingest_bytes` on a worker thread.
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

pub struct Config {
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
        return Err("fuzz-ingest needs at least one seed file".into());
    }
    // Panics are expected to be caught and reported here, not printed for every case.
    std::panic::set_hook(Box::new(|_| {}));

    let (job_tx, job_rx) = mpsc::channel::<Vec<u8>>();
    let (res_tx, res_rx) = mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || {
        for data in job_rx {
            let r = catch_unwind(AssertUnwindSafe(|| {
                let _ = mpe_ingest::ingest_bytes(&data, None);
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
        let data = mutate(&mut rng, &seeds[i].1, &seeds[j].1);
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
        "fuzz-ingest: {cases} cases in {:.0} s, {panics} panics, slowest case {:.2} s, peak memory {}",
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
