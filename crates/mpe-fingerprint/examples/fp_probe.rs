use mpe_fingerprint::*;
fn main() {
    let song = mpe_songgen::render(1, "ABABCB");
    let t0 = std::time::Instant::now();
    let (r, frames) = records(&song.pcm);
    let dt = t0.elapsed().as_secs_f64();
    let secs = song.pcm.len() as f64 / 22050.0;
    println!("{secs:.1} s, {frames} frames, {} records ({:.0}/s), {dt:.3} s", r.len(), r.len() as f64 / secs);
    // self match of a 10 s piece starting at 30 s with an offset
    let off = 30 * 22050 + 777;
    let q = Query::new(&song.pcm[off..off + 10 * 22050], None);
    let o = onset_of(&song.pcm);
    let ex = Print::from_artifact(&excerpt(&r, frames, &o, None)).unwrap();
    let full = Print::from_artifact(&artifact(&r, frames, None)).unwrap();
    let m = match_one(&q, &full);
    println!("10s piece vs full: {:?}", m.value.as_ref().map(|m| (m.matched, m.score, m.offset_samples, m.speed_ppm)));
    let qf = Query::new(&song.pcm, Some(o.clone()));
    let m = match_one(&qf, &ex);
    println!(
        "full vs excerpt: {:?} ex records {}",
        m.value.as_ref().map(|m| (m.matched, m.score, m.offset_samples, m.speed_ppm, m.confidence)),
        ex.records.len()
    );
    // delayed copy
    let mut d = vec![0.0f32; 12345];
    d.extend_from_slice(&song.pcm);
    let qd = Query::new(&d, None);
    let m = match_one(&qd, &ex);
    println!("delayed 12345: {:?}", m.value.as_ref().map(|m| (m.matched, m.score, m.offset_samples, m.speed_ppm)));
}
fn onset_of(p: &[f32]) -> Vec<f32> {
    mpe_beat::frontend::analyze(p).onset
}
