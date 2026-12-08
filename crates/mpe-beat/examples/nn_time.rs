//! Times the neural tier on random weights shaped like a model (BEAT-13 stand-in, native).
//! `cargo run --release -p mpe-beat --example nn_time -- <seconds> [stem head dim layers]`
use mpe_beat::nn::{self, weights};

fn main() {
    let a: Vec<usize> = std::env::args().skip(1).filter_map(|s| s.parse().ok()).collect();
    let secs = a.first().copied().unwrap_or(60);
    let shape = weights::Shape {
        stem_dim: a.get(1).copied().unwrap_or(32),
        head_dim: a.get(2).copied().unwrap_or(32),
        transformer_dim: a.get(3).copied().unwrap_or(128),
        n_layers: a.get(4).copied().unwrap_or(6),
    };
    let bytes = weights::random("timing", shape, 1);
    let w = weights::Weights::parse(&bytes).unwrap();
    let m = nn::BeatThis::from_weights(&w).unwrap();
    let pcm: Vec<f32> = (0..secs * 22_050).map(|i| if i % 11_025 < 300 { 0.5 } else { 0.0 }).collect();
    let t0 = std::time::Instant::now();
    let (n, spect) = nn::mel::log_mel(&pcm);
    let t1 = t0.elapsed();
    let _ = nn::model::predict(&m, &spect, n);
    println!(
        "{shape:?}: {} MB of weights, {secs} s of audio: front end {:.2} s, network {:.2} s",
        bytes.len() / 1_000_000,
        t1.as_secs_f64(),
        (t0.elapsed() - t1).as_secs_f64()
    );
}
