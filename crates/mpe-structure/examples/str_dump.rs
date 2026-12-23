//! Writes the StructureArtifact of the first N tier-2.2 songs (oracle beats) to a directory,
//! for schema validation: `cargo run --release -p mpe-structure --example str_dump -- <dir> [N]`.

use mpe_structure::selftest::oracle_beats;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = a.get(1).expect("usage: str_dump <dir> [N]");
    let n: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(6);
    std::fs::create_dir_all(dir).unwrap();
    for (seed, form) in mpe_songgen::corpus(n) {
        let song = mpe_songgen::render(seed, form);
        let b = oracle_beats(&song.pcm, &song.truth);
        let f = mpe_beat::frontend::analyze(&song.pcm);
        let st = mpe_structure::analyze_with_features(&f, &song.pcm, &b, &[]).value.expect("structure");
        let path = format!("{dir}/structure_songgen_{seed}_{form}.json");
        std::fs::write(&path, serde_json::to_string_pretty(&st).unwrap()).unwrap();
        println!("{path}");
    }
}
