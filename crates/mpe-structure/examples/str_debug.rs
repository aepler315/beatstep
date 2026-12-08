//! Prints the bar-level evidence for one tier-2.2 song against its truth:
//! `cargo run --release -p mpe-structure --example str_debug -- <seed>`.
#[path = "../tests/eval/mod.rs"]
mod eval;

use mpe_structure::{features, ssm};

fn main() {
    let seed: u64 = std::env::args().nth(1).and_then(|x| x.parse().ok()).unwrap_or(1);
    let form = mpe_songgen::FORMS[(seed as usize - 1) % mpe_songgen::FORMS.len()];
    let song = mpe_songgen::render(seed, form);
    let t = &song.truth;
    let f = mpe_beat::frontend::analyze(&song.pcm);
    let v = features::bar_vectors(&f, &song.pcm, &t.beats, &t.bars);
    let s = ssm::ssm(&v);
    let nv = ssm::multiscale_novelty(&s);
    let st = ssm::stripes(&s);
    let q = ssm::stripe_cue(s.n, &st);
    let e = ssm::evidence(&s);
    let mut lab = vec![String::new(); s.n];
    let mut ph_start = vec![false; s.n];
    let mut se_start = vec![false; s.n];
    for (si, sec) in t.sections.iter().enumerate() {
        for (pi, p) in t.phrases[sec.0..sec.0 + sec.1].iter().enumerate() {
            ph_start[p.0] = true;
            if pi == 0 {
                se_start[p.0] = true;
            }
            for l in &mut lab[p.0..p.0 + p.1] {
                *l = format!("{}{}", sec.2, si);
            }
        }
    }
    println!("{form} seed {seed}: {} bars, {} stripes", s.n, st.len());
    for k in 0..s.n {
        let mark = if se_start[k] {
            "SEC"
        } else if ph_start[k] {
            "ph "
        } else {
            "   "
        };
        println!("{k:3} {mark} {:4} N {:+.3} Q {:.2} E {:+.3}", lab[k], nv[k], q[k], e[k]);
    }
    // S within same label vs different labels
    let (mut same, mut ns, mut diff, mut nd) = (0.0, 0, 0.0, 0);
    let mut lo: f64 = 1.0;
    for i in 0..s.n {
        for j in 0..s.n {
            if i == j {
                continue;
            }
            let x = s.at(i, j);
            lo = lo.min(x);
            if lab[i].chars().next() == lab[j].chars().next() {
                same += x;
                ns += 1;
            } else {
                diff += x;
                nd += 1;
            }
        }
    }
    println!(
        "S same-label mean {:.3}, different-label mean {:.3}, min {:.3}",
        same / ns as f64,
        diff / nd.max(1) as f64,
        lo
    );
}
