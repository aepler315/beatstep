//! GEN-10 (spec 15): a live take borrows its studio level's motifs through the version
//! alignment (10 sec 7), on oracle beats and analysed structure.

use mpe_align::{align_version, Side};
use mpe_gen::{GenInput, GenParams, TileRules, Transfer};
use serde_json::{json, Value};

fn beats_art(pcm: &[f32], beats: &[i64], downbeats: &[usize], meter: usize) -> Value {
    let m: Vec<usize> = beats.iter().map(|_| meter).collect();
    let inten = mpe_beat::intensity(pcm, beats, &[], &m);
    let mut v = json!({
        "schema": "mpe.beats/1", "beats": beats, "downbeats": downbeats,
        "beat_intensity": inten, "free_regions": [],
    });
    v["id"] = mpe_core::content_id(&v).unwrap().into();
    v
}

struct Song {
    pcm: Vec<f32>,
    beats: Value,
    structure: Value,
}

fn song(pcm: Vec<f32>, beats: &[i64], downbeats: &[usize], meter: usize) -> Song {
    let b = beats_art(&pcm, beats, downbeats, meter);
    let f = mpe_beat::frontend::analyze(&pcm);
    let s = mpe_structure::analyze_with_features(&f, &pcm, &b, &[]).value.expect("structure");
    Song { pcm, beats: b, structure: s }
}

fn features(s: &Song) -> mpe_fingerprint::version::VersionFeatures {
    let ints = |v: &Value| -> Vec<i64> { v.as_array().unwrap().iter().filter_map(|x| x.as_i64()).collect() };
    let f = mpe_beat::frontend::analyze(&s.pcm);
    mpe_fingerprint::version::features(&f, &s.pcm, &ints(&s.beats["beats"]), &ints(&s.beats["downbeats"]))
}

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

#[test]
fn gen10_live_version_transfer() {
    let p = mpe_physics::default_profile();
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let params = GenParams::with(3, 0);
    let (mut moved, mut aligned) = (0usize, 0usize);
    for (i, (seed, form)) in mpe_songgen::corpus(4).into_iter().enumerate() {
        let r = mpe_songgen::render(seed, form);
        let st = song(r.pcm.clone(), &r.truth.beats, &r.truth.downbeats, r.truth.meter);
        let (sb, ss) = (id(&st.beats), id(&st.structure));
        let gi = |s: &Song, b: &str, t: &str, tr: Option<&Transfer>| {
            let (b, t) = (b.to_string(), t.to_string());
            let r = mpe_gen::generate(&GenInput {
                beats: &s.beats,
                beats_id: &b,
                structure: &s.structure,
                structure_id: &t,
                override_id: None,
                physics: &p,
                physics_id: &pid,
                rules: &rules,
                params: &params,
                check_softlocks: true,
                transfer: tr,
            });
            (r.value.expect("level"), r.diags)
        };
        let (studio, _) = gi(&st, &sb, &ss, None);
        for vs in 1..=2u64 {
            let l = mpe_songgen::live::live(seed, form, vs + 20 * i as u64);
            let lv = song(l.pcm.clone(), &l.truth.beats, &l.truth.downbeats, l.truth.meter);
            let a = Side::from_artifacts(&lv.beats, &lv.structure).unwrap();
            let b = Side::from_artifacts(&st.beats, &st.structure).unwrap();
            let o = align_version(&a, &features(&lv), &b, &features(&st));
            let al = o.value.unwrap().to_artifact(&id(&lv.beats), &sb, &o.diags);
            let key = studio.level["level_key"].as_str().unwrap().to_string();
            let tr = Transfer {
                alignment: &al,
                alignment_id: al["id"].as_str().unwrap(),
                reference_level_key: &key,
                reference_plan: &studio.plan,
                reference_structure: &st.structure,
            };
            let (lb, ls) = (id(&lv.beats), id(&lv.structure));
            let (plain, _) = gi(&lv, &lb, &ls, None);
            let (out, diags) = gi(&lv, &lb, &ls, Some(&tr));
            assert!(diags.iter().any(|d| d.code == "GEN_TRANSFER_RATE"), "seed {seed} v{vs}: no GEN_TRANSFER_RATE");
            assert_ne!(out.level["level_key"], plain.level["level_key"], "the transfer enters level_key");
            assert_eq!(out.level["inputs"]["reference_level_key"], json!(key));
            assert_eq!(out.report["passed"], json!(true), "seed {seed} v{vs}: transferred level verifies");
            let (m, n) = out.plan.transferred.unwrap();
            eprintln!("seed {seed} v{vs}: {m}/{n} actions in aligned bars transferred");
            moved += m;
            aligned += n;
        }
    }
    let share = moved as f64 / aligned as f64;
    eprintln!("GEN-10 transferred share {share:.3} ({moved}/{aligned})");
    assert!(share >= 0.80, "GEN-10 transferred share {share:.3}");
}
