//! Print a live variant's truth summary and write it as WAV.
//! `cargo run --release -p mpe-songgen --example live_probe -- <seed> <variant> [out.wav] [studio.wav]`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let var: u64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let form = mpe_songgen::FORMS[(seed as usize - 1) % mpe_songgen::FORMS.len()];
    let t0 = std::time::Instant::now();
    let s = mpe_songgen::live::live(seed, form, var);
    let t = &s.truth;
    println!(
        "{form} seed {seed} variant {var}: {:.1} s rendered in {:.2} s; tempo x{:.3}, transpose {}, rt60 {:.2}, crowd {:.1} dB, patch swap {}, edits {:?}",
        s.pcm.len() as f64 / 22_050.0,
        t0.elapsed().as_secs_f64(),
        t.tempo_factor, t.transpose, t.rt60, t.crowd_db, t.patch_swap, t.edits
    );
    println!("live sections: {:?}", t.sections.iter().map(|x| x.2.clone()).collect::<Vec<_>>());
    println!("section map: {:?}", t.section_map);
    println!("label map: {:?}", t.label_map);
    println!("bars {} ({} live-only)", t.bar_map.len(), t.bar_map.iter().filter(|b| b.is_none()).count());
    if let Some(p) = a.get(3) {
        write_wav(p, &s.pcm);
    }
    if let Some(p) = a.get(4) {
        write_wav(p, &mpe_songgen::render(seed, form).pcm);
    }
}

fn write_wav(p: &str, pcm: &[f32]) {
    let mut w = Vec::new();
    let n = pcm.len() as u32;
    w.extend(b"RIFF");
    w.extend((36 + n * 2).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(22_050u32.to_le_bytes());
    w.extend((22_050u32 * 2).to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend((n * 2).to_le_bytes());
    for v in pcm {
        w.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(p, w).unwrap();
}
