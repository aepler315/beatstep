//! Scores the analysis on the tier-2.2 corpus:
//! `cargo run --release -p mpe-structure --example str_eval -- [songs] [v]`.
#[path = "../tests/eval/mod.rs"]
mod eval;
use eval::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args.get(1).and_then(|x| x.parse().ok()).unwrap_or(14);
    let verbose = args.iter().any(|a| a == "v");
    let e2e = args.iter().any(|a| a == "e2e");
    let mut t = Totals::default();
    for (seed, form) in mpe_songgen::corpus(n) {
        let r = if e2e { run(seed, form) } else { run_oracle(seed, form) };
        println!("{}", score(&r, &mut t));
        if verbose {
            println!("{}", detail(&r));
        }
        if e2e {
            println!("{}", beat_report(&r));
        }
    }
    let mean = t.labels.iter().sum::<f64>() / t.labels.len().max(1) as f64;
    println!(
        "TOTAL bars {:.3} phrases {:.3} (8 as 4+4: {:.3}) sections {:.3} labels(mean) {:.3} key-change {}/{}",
        f_of(t.bars),
        f_of(t.phrases),
        f_of(t.phrases4),
        f_of(t.sections),
        mean,
        t.key_change_ok.0,
        t.key_change_ok.1
    );
}

#[allow(dead_code)]
pub fn beat_report(r: &Run) -> String {
    let est: Vec<i64> = r.beats["beats"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect();
    let tol = (0.07 * 22050.0) as i64;
    let fb = f_measure(&est, &r.truth.beats, tol);
    let downs: Vec<usize> =
        r.beats["downbeats"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as usize).collect();
    let dt: Vec<i64> = downs.iter().map(|&d| est[d]).collect();
    let rt: Vec<i64> = r.truth.downbeats.iter().map(|&d| r.truth.beats[d]).collect();
    let fd = f_measure(&dt, &rt, tol);
    let mut hist = vec![0usize; r.truth.meter];
    for &d in &dt {
        let i = r.truth.beats.iter().enumerate().min_by_key(|(_, &b)| (b - d).abs()).unwrap().0;
        hist[i % r.truth.meter] += 1;
    }
    format!(
        "   phase hist {hist:?} beats F {:.3} ({}/{}) bpm_milli {} downbeats F {:.3} ({}/{})",
        f_of(fb),
        est.len(),
        r.truth.beats.len(),
        r.beats["tempo_bpm_milli"],
        f_of(fd),
        dt.len(),
        rt.len()
    )
}
