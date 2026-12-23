//! GEN-01..12 (spec 15), as far as they run without the real-music corpus.

mod common;
use common::*;
use mpe_gen::{GenParams, TileRules};
use serde_json::Value;

fn codes(level: &Value) -> Vec<String> {
    level["diagnostics"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect()
}

#[test]
fn gen01_same_inputs_same_bytes() {
    for d in [1u8, 3, 5] {
        let a = gen(d, 7);
        let b = gen(d, 7);
        assert_eq!(mpe_core::jcs(&a.level).unwrap(), mpe_core::jcs(&b.level).unwrap(), "d{d}");
        assert_eq!(a.report, b.report);
    }
    // Salt changes the level.
    assert_ne!(gen(3, 1).level["level_key"], gen(3, 2).level["level_key"]);
}

#[test]
fn gen02_art_is_not_an_input() {
    // Tileset art enters only the skin (M4); the level depends on physics and rules ids alone.
    let p = physics();
    let r1 = TileRules::default_for(&p.id());
    let r2 = TileRules::default_for(&p.id());
    let b = fixture("beats_click_120");
    let s = fixture("structure_ABABCB");
    let a = gen_with(&b, &s, &p, &r1, &GenParams::with(4, 0));
    let c = gen_with(&b, &s, &p, &r2, &GenParams::with(4, 0));
    assert_eq!(a.level, c.level);
}

#[test]
fn gen03_physics_change_keeps_plan() {
    let p = physics();
    let mut q = p;
    q.run_speed = p.run_speed * 9 / 10;
    q.jump_velocity = p.jump_velocity * 21 / 20;
    let b = fixture("beats_click_120");
    let s = fixture("structure_ABABCB");
    let params = GenParams::with(4, 0);
    let a = gen_with(&b, &s, &p, &TileRules::default_for(&p.id()), &params);
    let c = gen_with(&b, &s, &q, &TileRules::default_for(&q.id()), &params);
    assert_eq!(a.level["plan_key"], c.level["plan_key"]);
    assert_ne!(a.level["level_key"], c.level["level_key"]);
    let plan = |o: &mpe_gen::GenOutput| -> Vec<(i64, String, String)> {
        o.plan.actions.iter().map(|x| (x.p.tick, format!("{:?}", x.verb), format!("{:?}", x.class))).collect()
    };
    assert_eq!(plan(&a), plan(&c), "same musical plan");
    assert_ne!(a.level["grid"]["rle"], c.level["grid"]["rle"], "new geometry");
    assert_eq!(c.report["passed"], true, "{}", c.report);
    // Physics shapes the plan only through Δmin's `min_flight + 2` term (SPEC-NOTES 34b). Where that
    // term does not bind (d1..d4 with these profiles), every difficulty keeps the plan and its key.
    for d in 1..=4u8 {
        let params = GenParams::with(d, 0);
        let rate = mpe_gen::plan::Shape::unbound(&mpe_gen::difficulty(d)).min_spacing;
        for x in [&p, &q] {
            assert!(mpe_gen::min_flight(x) + 2 <= rate, "d{d}: physics binds Δmin, so this tests nothing");
        }
        let (ka, pa) = plan_of(&b, &s, &p, &TileRules::default_for(&p.id()), &params);
        let (kc, pc) = plan_of(&b, &s, &q, &TileRules::default_for(&q.id()), &params);
        assert_eq!(ka, kc, "d{d}: same plan key");
        assert_eq!(pa, pc, "d{d}: same musical plan");
    }
}

/// `(plan_key, the whole plan as text)` without building geometry.
fn plan_of(
    b: &Value,
    s: &Value,
    p: &mpe_physics::PhysicsProfile,
    rules: &TileRules,
    params: &GenParams,
) -> (String, String) {
    let pid = p.id();
    let inp = mpe_gen::GenInput {
        beats: b,
        beats_id: b["id"].as_str().unwrap_or("sha256:00"),
        structure: s,
        structure_id: s["id"].as_str().unwrap_or("sha256:00"),
        override_id: None,
        physics: p,
        physics_id: &pid,
        rules,
        params,
        check_softlocks: true,
        transfer: None,
    };
    let (plan_key, _) = mpe_gen::keys(&inp);
    let plan = mpe_gen::make_plan(&inp, &plan_key);
    (plan_key, format!("{plan:?}"))
}

fn verbs(plan: &str) -> Vec<&str> {
    plan.split("verb: ").skip(1).map(|t| t.split(',').next().unwrap()).collect()
}

/// Physics and tile rules shape the plan (10 sec 3.3, 3.5), so they enter `plan_key` wherever they
/// change it, and one plan key never names two plans (SPEC-NOTES 34b).
#[test]
fn plan_key_names_one_plan() {
    let p = physics();
    // `min_flight` well above d4's and d5's rate spacing, and below d5's.
    let mut heavy = p;
    heavy.gravity_up = p.gravity_up * 2 / 3;
    heavy.gravity_down = p.gravity_down * 2 / 3;
    heavy.gravity_release = p.gravity_release * 2 / 3;
    let mut light = p;
    light.gravity_up = p.gravity_up * 3 / 2;
    light.gravity_down = p.gravity_down * 3 / 2;
    light.gravity_release = p.gravity_release * 3 / 2;
    let mut q = p;
    q.run_speed = p.run_speed * 9 / 10;
    q.jump_velocity = p.jump_velocity * 21 / 20;
    let rate = |d: u8| mpe_gen::plan::Shape::unbound(&mpe_gen::difficulty(d)).min_spacing;
    assert_eq!((mpe_gen::min_flight(&p), rate(5)), (74, 75), "the default profile binds Δmin at d5");
    assert!(mpe_gen::min_flight(&heavy) + 2 > rate(4));
    assert!(mpe_gen::min_flight(&light) + 2 <= rate(5));

    let songs = [
        (fixture("beats_click_120"), fixture("structure_ABABCB")),
        (fixture("beats_ramp_90_150"), fixture("structure_ABABCB")),
    ];
    let mut seen: std::collections::BTreeMap<String, String> = Default::default();
    let mut n = 0;
    for (b, s) in &songs {
        for d in 1..=5u8 {
            let params = GenParams::with(d, 0);
            let mut at = |x: &mpe_physics::PhysicsProfile, hazards: bool| {
                let mut rules = TileRules::default_for(&x.id());
                rules.allow_hazards = hazards;
                let (k, plan) = plan_of(b, s, x, &rules, &params);
                let prev = seen.entry(k.clone()).or_insert_with(|| plan.clone());
                assert_eq!(*prev, plan, "d{d}: plan key {k} names two plans");
                n += 1;
                (k, plan)
            };
            let (kp, pp) = at(&p, true);
            let (kh, ph) = at(&heavy, true);
            let (kl, pl) = at(&light, true);
            let (kq, _) = at(&q, true);
            let (kn, pn) = at(&p, false);
            at(&heavy, false);
            at(&light, false);
            // Physics: keyed exactly where `min_flight + 2` binds Δmin.
            if d <= 3 {
                assert_eq!((&kh, &ph), (&kp, &pp), "d{d}: heavy physics does not bind");
            } else {
                assert_ne!(kh, kp, "d{d}: heavy physics binds Δmin");
                assert_ne!(ph, pp, "d{d}: heavy physics changes the plan");
            }
            if d == 5 {
                assert_ne!(kl, kp, "d5: the default profile binds Δmin, the light one does not");
            } else {
                assert_eq!((&kl, &pl), (&kp, &pp), "d{d}: neither profile binds");
            }
            if d <= 4 {
                assert_eq!(kq, kp, "d{d}: GEN-03's profile does not bind");
            }
            // Rules: hazard permission is keyed where the difficulty row draws hazards.
            if mpe_gen::difficulty(d).hazards {
                assert_ne!(kn, kp, "d{d}: no hazards changes the motif weights");
                assert!(!verbs(&pn).contains(&"HopHazard"), "d{d}: hazard hop without hazards");
            } else {
                assert_eq!((&kn, &pn), (&kp, &pp), "d{d}: the row has no hazards");
            }
        }
    }
    // Hazard permission really changes the motifs somewhere, so the key change is not idle.
    let (b, s) = &songs[0];
    let with = plan_of(b, s, &p, &TileRules::default_for(&p.id()), &GenParams::with(3, 0)).1;
    let mut rules = TileRules::default_for(&p.id());
    rules.allow_hazards = false;
    let without = plan_of(b, s, &p, &rules, &GenParams::with(3, 0)).1;
    assert!(verbs(&with).contains(&"HopHazard") && verbs(&with) != verbs(&without));
    assert_eq!(n, 2 * 5 * 7);
}

#[test]
fn gen04_actions_on_grid_and_spaced() {
    for d in 1..=5u8 {
        let o = gen(d, 0);
        let plan = &o.plan;
        for a in &plan.actions {
            if !a.p.free {
                assert!(plan.grid_ticks.binary_search(&a.p.tick).is_ok(), "d{d}: tick {} not on the grid", a.p.tick);
            }
        }
        for w in plan.actions.windows(2) {
            assert!(w[1].p.tick - w[0].p.tick >= plan.min_spacing, "d{d}: spacing below Δmin");
        }
        for a in o.level["actions"].as_array().unwrap() {
            let t = a["tick"].as_i64().unwrap();
            assert!(plan.actions.iter().any(|p| p.p.tick == t), "level action not from the plan");
        }
    }
}

fn sweep_set() -> Vec<(String, Value, Value)> {
    let mut v = vec![("click120".to_string(), fixture("beats_click_120"), fixture("structure_ABABCB"))];
    let ramp = fixture("beats_ramp_90_150");
    let n = ramp["beats"].as_array().unwrap().len();
    v.push(("ramp".into(), ramp, synth_structure(n, "ABACAB", 2, &[])));
    for (bpm, labels) in [(90, "ABAB"), (128, "AABBA"), (150, "ABCAB"), (174, "ABAB")] {
        let n = 128;
        v.push((format!("synth{bpm}"), synth_beats(bpm, n, bpm as u64, &[]), synth_structure(n, labels, 2, &[])));
    }
    v
}

/// GEN-05 and GEN-06 on a reduced sweep (the full 10 000 runs with `mpe-cli gen-sweep`).
#[test]
fn gen05_06_sweep_verifies() {
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    let mut runs = 0;
    let mut sections = 0;
    let mut fallbacks = 0;
    for (name, b, s) in sweep_set() {
        for d in 1..=5u8 {
            for salt in 0..2u32 {
                let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, salt));
                runs += 1;
                assert_eq!(o.report["passed"], true, "{name} d{d} salt {salt}: {}", o.report["failures"]);
                assert_eq!(o.report["softlock_free"], true, "{name} d{d} salt {salt}");
                assert!(!codes(&o.level).contains(&"GEN_UNVERIFIED".to_string()));
                sections += o.plan.sections.len();
                fallbacks += codes(&o.level).iter().filter(|c| *c == "GEN_FALLBACK").count();
            }
        }
    }
    eprintln!("GEN-05: {runs} runs verified; section fallback rate {fallbacks}/{sections}");
}

#[test]
fn gen07_motif_agreement() {
    for d in 1..=5u8 {
        let o = gen(d, 3);
        let plan = &o.plan;
        let mut same = 0;
        let mut total = 0;
        for s in plan.sections.iter().filter(|s| s.repeat_index > 0) {
            let base = &plan.motifs[&s.label_index];
            for a in plan.actions.iter().filter(|a| a.section == s.index) {
                if let Some(&(v, c)) = base.get(&a.p.slot) {
                    total += 1;
                    same += usize::from(v == a.verb && c == a.class);
                }
            }
        }
        assert!(total > 0);
        assert!(same * 100 >= total * 75, "d{d}: motif agreement {same}/{total}");
    }
}

#[test]
fn gen08_windows_match_rules() {
    let p = physics();
    for d in 1..=5u8 {
        let o = gen(d, 0);
        let diff = mpe_gen::difficulty(d);
        let wt = mpe_core::decimal::round_div64(diff.window_ms * 240, 1000);
        let start = o.level["start_tick"].as_i64().unwrap();
        let acts = o.level["actions"].as_array().unwrap();
        let mut table = mpe_physics::JumpTable::new(&p, 8);
        let full = table.full_hold;
        let mut prev_latest: Option<i64> = None;
        for (i, a) in acts.iter().enumerate() {
            let g = |k: &str| a[k].as_i64().unwrap();
            let (t, e, l) = (g("tick"), g("window_early_ticks"), g("window_late_ticks"));
            if a["kind"] == "drop" {
                assert_eq!((e, l), (0, 0));
                prev_latest = Some(g("land_latest_tick"));
                continue;
            }
            let want_e = match prev_latest {
                Some(lp) => wt.min(t - lp + p.jump_buffer_ticks as i64),
                None => wt,
            }
            .max(0)
            .min(t - start);
            assert_eq!(e, want_e, "d{d} action {i}: early window");
            // L = W_t cut so the late landing (holds h ± hold_tol) lands within the jump buffer
            // of the next on-beat press (C6, SPEC-NOTES 34f).
            let hold = g("hold_ticks") as u32;
            let dy = g("dy");
            let hmin = hold.saturating_sub(diff.hold_tol as u32).max(1);
            let hseq = (hold + diff.hold_tol as u32).min(full);
            let maxland = (hmin..=hseq).filter_map(|h| table.landing(h, dy)).max().unwrap() as i64;
            let tn = acts.get(i + 1).map(|n| n["tick"].as_i64().unwrap());
            let want_l = match tn {
                Some(tn) => wt.min(tn + p.jump_buffer_ticks as i64 - t - maxland),
                None => l, // the goal bound is internal
            };
            assert_eq!(l, want_l, "d{d} action {i}: late window");
            assert!(l <= wt && e <= wt);
            prev_latest = Some(g("land_latest_tick"));
        }
    }
}

/// C6 (SPEC-NOTES 34f): a late press held to `hold + hold_tol` lands within the jump buffer of
/// the next on-beat press, and `land_latest_tick` counts that hold.
#[test]
fn gen08b_long_late_holds_leave_the_next_press_alive() {
    let p = physics();
    let buffer = p.jump_buffer_ticks as i64;
    let n = 128;
    let mut cases: Vec<(String, Value, Value, u8)> = (1..=5u8)
        .map(|d| (format!("click d{d}"), fixture("beats_click_120"), fixture("structure_ABABCB"), d))
        .collect();
    cases.push(("synth d3".into(), synth_beats(120, n, 9, &[(80, 100)]), synth_structure(n, "ABCB", 2, &[2]), 3));
    let mut table = mpe_physics::JumpTable::new(&p, 8);
    let full = table.full_hold;
    let mut checked = 0;
    for (name, b, s, d) in cases {
        let rules = TileRules::default_for(&p.id());
        let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, 0));
        assert_eq!(o.report["passed"], true, "{name}: {}", o.report["failures"]);
        let tol = mpe_gen::difficulty(d).hold_tol as u32;
        let acts = o.level["actions"].as_array().unwrap();
        for (i, w) in acts.windows(2).enumerate() {
            let (a, nx) = (&w[0], &w[1]);
            if a["kind"] != "jump" || nx["kind"] != "jump" {
                continue;
            }
            let g = |v: &Value, k: &str| v[k].as_i64().unwrap();
            let hold = g(a, "hold_ticks") as u32;
            let hseq = (hold + tol).min(full);
            let Some(fl) = table.landing(hseq, g(a, "dy")) else { continue };
            let long_late = g(a, "tick") + g(a, "window_late_ticks") + fl as i64;
            assert!(g(a, "land_latest_tick") >= long_late, "{name} action {i}: latest landing misses the long hold");
            let first_press = g(nx, "tick") - g(nx, "window_early_ticks");
            assert!(
                long_late <= first_press + buffer,
                "{name} action {i}: lands at {long_late}, after the next press at {first_press} + {buffer}"
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "only {checked} pairs checked");
}

/// Checkpoints stand at their sample's column (10 sec 4.2, 13 sec 4): a section's checkpoint is
/// at the column where its zone starts, on solid ground (SPEC-NOTES 34g). The d4 salt 0 click
/// level used to move section 2's checkpoint four columns past a pit and keep its sample.
#[test]
fn gen10b_checkpoints_stay_on_their_sample() {
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    let mut checked = 0;
    for (fx, sx) in [("beats_click_120", "structure_ABABCB"), ("beats_ramp_90_150", "structure_ABABCB")] {
        for d in 1..=5u8 {
            for salt in 0..3u32 {
                let o = gen_with(&fixture(fx), &fixture(sx), &p, &rules, &GenParams::with(d, salt));
                let zones = o.level["zones"].as_array().unwrap();
                for cp in o.level["checkpoints"].as_array().unwrap() {
                    let sec = cp["section"].as_u64().unwrap();
                    if sec == 0 {
                        continue;
                    }
                    let z = zones.iter().find(|z| z["section"].as_u64() == Some(sec)).unwrap();
                    assert_eq!(cp["tx"], z["tx0"], "{fx} d{d} salt {salt}: section {sec} checkpoint {cp}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked >= 60, "only {checked} checkpoints checked");
}

#[test]
fn gen09_free_play_is_unjudged() {
    let n = 128;
    let b = synth_beats(120, n, 9, &[(80, 100)]);
    let s = synth_structure(n, "ABCB", 2, &[2]);
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    let o = gen_with(&b, &s, &p, &rules, &GenParams::with(3, 0));
    assert_eq!(o.report["passed"], true, "{}", o.report["failures"]);
    let zones = o.level["zones"].as_array().unwrap();
    assert_eq!(zones[2]["free_play"], true);
    let beats = b["beats"].as_array().unwrap();
    let (fa, fb) = (beats[80].as_i64().unwrap(), beats[100].as_i64().unwrap());
    let free_sec = o.plan.sections[2].clone();
    let mut free_actions = 0;
    for a in o.level["actions"].as_array().unwrap() {
        let bi = a["beat_index"].as_u64().unwrap() as usize;
        let smp = beats[bi].as_i64().unwrap();
        let in_free = a["section"] == 2 || (smp >= fa && smp < fb);
        if in_free {
            free_actions += 1;
            assert!(a.get("subdivision").is_none(), "free-play action carries a subdivision");
        }
    }
    assert!(free_actions > 0, "free play still gets obstacles");
    assert!(free_sec.free_play);
}

#[test]
fn gen11_extreme_rule_falls_back_and_verifies() {
    let p = physics();
    let mut rules = TileRules::default_for(&p.id());
    rules.platform_min_tiles = 200;
    let o = gen_with(&fixture("beats_click_120"), &fixture("structure_ABABCB"), &p, &rules, &GenParams::with(4, 0));
    assert!(codes(&o.level).contains(&"GEN_FALLBACK".to_string()), "{:?}", codes(&o.level));
    assert_eq!(o.report["passed"], true, "{}", o.report["failures"]);
}

/// GEN-12: a 10-minute song at d5. Spec 14 sec 5.1 asks for ≤ 0.5 s generation plus ≤ 1 s
/// verification on desktop; the assert is looser so shared CI runners do not flake.
#[test]
fn gen12_ten_minute_song_d5() {
    let n = 1200; // 10 minutes at 120 BPM
    let b = synth_beats(120, n, 12, &[]);
    let s = synth_structure(n, "ABABCBABABCBABABCBAB", 4, &[]);
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    let t = std::time::Instant::now();
    let o = gen_with(&b, &s, &p, &rules, &GenParams::with(5, 0));
    let el = t.elapsed();
    eprintln!(
        "GEN-12: {} actions, width {}, {:?} (generation + verification)",
        o.level["actions"].as_array().unwrap().len(),
        o.level["grid"]["width"],
        el
    );
    assert_eq!(o.report["passed"], true, "{}", o.report["failures"]);
    assert!(el.as_secs_f64() < 6.0, "{el:?}");
}

fn level_grid(level: &Value) -> mpe_core::grid::Grid {
    let g = &level["grid"];
    mpe_core::grid::decode_rle(
        g["width"].as_u64().unwrap() as u32,
        g["height"].as_u64().unwrap() as u32,
        g["origin_ty"].as_i64().unwrap() as i32,
        g["rle"].as_str().unwrap(),
    )
    .unwrap()
}

/// GEN-06 with trenches (non-lethal pits), and the fast softlock check against the full graph.
#[test]
fn gen06_trenches_and_full_graph_agree() {
    use mpe_physics::reach::{build_graph, softlocks_fast, ReachParams};
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    for d in [3u8, 5] {
        let mut params = GenParams::with(d, 0);
        params.lethal_pits = mpe_gen::Pits::Never;
        let o = gen_with(&fixture("beats_click_120"), &fixture("structure_ABABCB"), &p, &rules, &params);
        assert_eq!(o.report["passed"], true, "d{d}: {}", o.report["failures"]);
        let g = level_grid(&o.level);
        let spawn = (o.level["spawn"]["x"].as_i64().unwrap(), 4);
        let goal = (o.level["goal"]["tx"].as_i64().unwrap() * mpe_physics::U, o.level["goal"]["ty"].as_i64().unwrap());
        let full = build_graph(&g, &p, &ReachParams::default());
        let s = full.segment_of(spawn.0, spawn.1, &p).unwrap();
        let gl = full.segment_of(goal.0, goal.1, &p).unwrap();
        let want: Vec<_> = full.softlocks(s, gl).into_iter().map(|i| full.segments[i]).collect();
        assert!(want.is_empty(), "d{d}: {want:?}");
        assert_eq!(softlocks_fast(&g, &p, &ReachParams::default(), spawn, goal).unwrap(), want);
    }
}

fn try_gen(beats: &Value, structure: &Value, p: &mpe_physics::PhysicsProfile) -> mpe_core::Outcome<mpe_gen::GenOutput> {
    let rules = TileRules::default_for(&p.id());
    let params = GenParams::with(3, 0);
    let pid = p.id();
    mpe_gen::generate(&mpe_gen::GenInput {
        beats,
        beats_id: "sha256:00",
        structure,
        structure_id: "sha256:00",
        override_id: None,
        physics: p,
        physics_id: &pid,
        rules: &rules,
        params: &params,
        check_softlocks: true,
        transfer: None,
    })
}

fn too_long(o: &mpe_core::Outcome<mpe_gen::GenOutput>) -> bool {
    o.value.is_none() && o.diags.iter().any(|d| d.code == "GEN_TOO_LONG")
}

/// Huge beat timestamps are refused with `GEN_TOO_LONG` before any column, plan point or
/// verification tick is allocated (and without overflowing).
#[test]
fn gen_too_long_refused_before_building() {
    let p = physics();
    let s = synth_structure(8, "A", 2, &[]);
    for last in [1i64 << 40, i64::MAX] {
        let mut b = synth_beats(120, 8, 1, &[]);
        b["beats"].as_array_mut().unwrap().push(serde_json::json!(last));
        let o = try_gen(&b, &s, &p);
        assert!(too_long(&o), "last beat {last}: {:?}", o.diags);
    }
    // A runner that never moves keeps the grid narrow; the song's length is still bounded.
    let mut still = p;
    still.run_speed = 0;
    let mut b = synth_beats(120, 8, 1, &[]);
    b["beats"].as_array_mut().unwrap().push(serde_json::json!(1i64 << 40));
    assert!(too_long(&try_gen(&b, &s, &still)));
    // No beats: one free-play section as long as the audio.
    let b = serde_json::json!({"schema": "mpe.beats/1", "audio": {"canonical_frames": 1i64 << 40}, "beats": []});
    assert!(too_long(&try_gen(&b, &s, &still)));
    // A three-hour song is not refused.
    let b = serde_json::json!({"schema": "mpe.beats/1", "audio": {"canonical_frames": 3 * 3600 * 22050}, "beats": []});
    for q in [p, still] {
        let o = try_gen(&b, &s, &q);
        assert!(o.value.is_some(), "{:?}", o.diags);
    }
    // A fast runner and the widest tile band give the same song a grid of too many cells to
    // skin or play, though it is narrower than the width cap.
    let mut fast = p;
    fast.run_speed *= 4;
    let mut rules = TileRules::default_for(&fast.id());
    rules.band_tiles = 256;
    let params = GenParams::with(3, 0);
    let pid = fast.id();
    let o = mpe_gen::generate(&mpe_gen::GenInput {
        beats: &b,
        beats_id: "sha256:00",
        structure: &s,
        structure_id: "sha256:00",
        override_id: None,
        physics: &fast,
        physics_id: &pid,
        rules: &rules,
        params: &params,
        check_softlocks: true,
        transfer: None,
    });
    assert!(too_long(&o) && o.diags.iter().any(|d| d.message.contains("cells")), "{:?}", o.diags);
}

/// A structure from a longer analysis: the second section starts past the last beat. The plan
/// falls back to one section over the whole song instead of indexing past the beats.
#[test]
fn structure_past_last_beat_falls_back() {
    let b = synth_beats(120, 4, 1, &[]);
    let s = serde_json::json!({
        "schema": "mpe.structure/1",
        "bars": [{"start_beat": 0, "meter": 4}, {"start_beat": 4, "meter": 4}],
        "phrases": [{"start_bar": 0, "bars": 1}, {"start_bar": 1, "bars": 1}],
        "sections": [
            {"label": "A", "label_index": 0, "repeat_index": 0, "intensity": 500, "start_phrase": 0, "phrases": 1},
            {"label": "B", "label_index": 1, "repeat_index": 0, "intensity": 500, "start_phrase": 1, "phrases": 1},
        ],
    });
    let song = mpe_gen::plan::Song::from_beats(&b);
    let (secs, _) = mpe_gen::plan::sections(&song, &s);
    assert_eq!(secs.len(), 1);
    assert_eq!((secs[0].start_beat, secs[0].end_beat), (0, 4));
    let o = try_gen(&b, &s, &physics());
    assert!(o.value.is_some(), "{:?}", o.diags);
}

/// C2 (10 sec 5.4): a walk-off `drop` never descends more than the tile rules' `max_drop_tiles`,
/// even with a `↓` class on a platform two or more rows above the base floor.
#[test]
fn drop_respects_rule_max_drop_tiles() {
    let p = physics();
    let mut rules = TileRules::default_for(&p.id());
    rules.max_drop_tiles = 1;
    let mut drops = 0;
    for (name, b, s) in sweep_set() {
        for d in 3..=5u8 {
            for salt in 0..2u32 {
                let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, salt));
                for a in o.level["actions"].as_array().unwrap() {
                    let dy = a["dy"].as_i64().unwrap();
                    assert!(dy >= -1, "{name} d{d} salt {salt}: {} with dy {dy}", a["verb"]);
                    drops += usize::from(a["kind"] == "drop");
                }
            }
        }
    }
    assert!(drops > 0, "the sweep placed no drops, so it tests nothing");
}

/// An imported structure whose section claims ~10^12 phrases resolves against the phrases that
/// exist instead of counting through every index.
#[test]
fn huge_section_phrase_count_is_bounded() {
    let b = synth_beats(120, 32, 1, &[]);
    let mut s = synth_structure(32, "A", 2, &[]);
    s["sections"][0]["phrases"] = serde_json::json!(1u64 << 40);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let song = mpe_gen::plan::Song::from_beats(&b);
        let (secs, _) = mpe_gen::plan::sections(&song, &s);
        let _ = tx.send((secs.len(), secs[0].start_beat, secs[0].end_beat, secs[0].phrases.len()));
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("sections() did not finish in 20 s");
    assert_eq!(got, (1, 0, 32, 2));
    // A start phrase near the top of the range neither overflows nor loops.
    let b = synth_beats(120, 32, 1, &[]);
    let mut s = synth_structure(32, "A", 2, &[]);
    s["sections"][0]["start_phrase"] = serde_json::json!(u64::MAX - 1);
    s["sections"][0]["phrases"] = serde_json::json!(u64::MAX);
    let song = mpe_gen::plan::Song::from_beats(&b);
    let (secs, _) = mpe_gen::plan::sections(&song, &s);
    assert_eq!((secs.len(), secs[0].start_beat, secs[0].end_beat), (1, 0, 32));
}

/// 10 sec 4.4: a recording with no beats is one free-play section, and free play still gets
/// obstacles (time-based points after a finite intro run).
#[test]
fn beatless_song_gets_free_play_obstacles() {
    let p = physics();
    let b = serde_json::json!({"schema": "mpe.beats/1", "audio": {"canonical_frames": 60 * 22050}, "beats": []});
    let s = synth_structure(0, "", 1, &[]);
    let o = try_gen(&b, &s, &p);
    let out = o.value.unwrap_or_else(|| panic!("{:?}", o.diags));
    let acts = out.level["actions"].as_array().unwrap();
    assert!(acts.len() >= 10, "only {} actions in a 60 s beatless level", acts.len());
    assert!(acts.iter().all(|a| a.get("subdivision").is_none()));
    let first = acts[0]["tick"].as_i64().unwrap();
    assert!(first >= out.plan.start_tick + 2 * mpe_core::TICK_HZ, "first action at {first} is inside the intro run");
    assert_eq!(out.level["zones"][0]["free_play"], true);
    assert_eq!(out.report["passed"], true, "{}", out.report["failures"]);
    assert_eq!(out.report["softlock_free"], true);
}

/// 10 sec 2.1: `X(t)` is the exact flat run, also when reaching run speed takes more than the
/// ticks the runner simulates up front.
#[test]
fn runner_matches_physics_for_slow_acceleration() {
    use mpe_physics::{step, Body, Input, Tiles, U};
    struct Floor;
    impl Tiles for Floor {
        fn tile(&self, _tx: i64, ty: i64) -> u8 {
            if ty < mpe_gen::world::FLOOR_TY {
                mpe_core::grid::SOLID
            } else {
                0
            }
        }
        fn kill_y(&self) -> i64 {
            i64::MIN / 4
        }
    }
    for (run_speed, accel) in [(10_000, 1), (10_000, 3), (9_999, 2), (500, 0), (2185, 137)] {
        let mut q = physics();
        q.run_speed = run_speed;
        q.ground_accel = accel;
        let start = 37;
        let r = mpe_gen::world::Runner::new(&q, start, mpe_gen::SPAWN_X);
        let mut b = Body::new(mpe_gen::SPAWN_X, mpe_gen::world::FLOOR_TY * U, true);
        assert_eq!(r.x(start), b.x);
        for t in start + 1..=start + 12_000 {
            step(&mut b, &q, &Floor, Input::right(false));
            assert_eq!(r.x(t), b.x, "run_speed {run_speed}, accel {accel}, tick {t}");
        }
    }
}

/// The stand-in structure (until M6) gives a verified level for a song whose first downbeat
/// is not beat 0 and whose meter changes once.
#[test]
fn stand_in_structure_from_downbeats_verifies() {
    let mut b = synth_beats(128, 300, 5, &[]);
    let downs: Vec<usize> = (2..140).step_by(4).chain((142..300).step_by(3)).collect();
    b["downbeats"] = serde_json::json!(downs);
    let s = mpe_gen::synth::structure_from_beats(&b);
    assert_eq!(s["bars"][0]["start_beat"], 2);
    assert_eq!(s["bars"][35]["meter"], 3);
    assert_eq!(s["id"], mpe_core::content_id(&s).unwrap().as_str());
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    for d in 1..=5 {
        let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, 0));
        assert_eq!(o.report["passed"], true, "d{d}: {}", o.report["failures"]);
    }
}

/// Plans a studio song and a live take of it with a hand-made version alignment at `ratio`,
/// and checks every live action against the studio action at the same point in time, where
/// there is one: `(live bar, slot) -> (studio bar, slot)` is `want`. Every bar is 4 beats.
fn check_ratio_transfer(ratio: &str, studio_bpm: i64, live_bars: usize, want: fn(usize, u32) -> Option<(usize, u32)>) {
    use mpe_gen::{make_plan, GenInput, Transfer};
    use serde_json::json;
    let p = physics();
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let params = GenParams::with(5, 0);
    let plan_of = |beats: &Value, st: &Value, tr: Option<&Transfer>| {
        let (bid, sid) = (beats["id"].as_str().unwrap().to_string(), st["id"].as_str().unwrap().to_string());
        let inp = GenInput {
            beats,
            beats_id: &bid,
            structure: st,
            structure_id: &sid,
            override_id: None,
            physics: &p,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
            transfer: tr,
        };
        let (plan_key, _) = mpe_gen::keys(&inp);
        make_plan(&inp, &plan_key)
    };
    // the same music: the studio beat grid is `studio_bpm / 120` times as dense as the live one
    let studio_beats = live_bars * 4 * studio_bpm as usize / 120;
    let (sb, ss) = (synth_beats(studio_bpm, studio_beats, 11, &[]), synth_structure(studio_beats, "ABABCB", 1, &[]));
    let studio = plan_of(&sb, &ss, None);
    let (lb, ls) = (synth_beats(120, live_bars * 4, 12, &[]), synth_structure(live_bars * 4, "ABABCB", 1, &[]));
    // bar pairs in order, as `align_version` writes them
    let pairs: Vec<Value> = match ratio {
        "1:2" => (0..live_bars).flat_map(|a| [json!([a, 2 * a]), json!([a, 2 * a + 1])]).collect(),
        _ => (0..live_bars).map(|a| json!([a, a / 2])).collect(),
    };
    let mut al = json!({"schema": "mpe.alignment/1", "kind": "version", "beat_ratio": ratio, "bar_pairs": pairs});
    al["id"] = json!(mpe_core::content_id(&al).unwrap());
    let key = "sha256:".to_string() + &"5".repeat(64);
    let tr = Transfer {
        alignment: &al,
        alignment_id: al["id"].as_str().unwrap(),
        reference_level_key: &key,
        reference_plan: &studio,
        reference_structure: &ss,
    };
    let live = plan_of(&lb, &ls, Some(&tr));
    let at: std::collections::BTreeMap<(usize, u32), _> =
        studio.actions.iter().map(|a| ((a.p.beat / 4, a.p.slot % 64), (a.verb, a.class))).collect();
    let (mut checked, mut late, mut wrong) = (0, 0, Vec::new());
    for a in &live.actions {
        let (bar, s) = (a.p.beat / 4, a.p.slot % 64);
        if let Some(&w) = want(bar, s).and_then(|k| at.get(&k)) {
            checked += 1;
            late += usize::from(s >= 8);
            if (a.verb, a.class) != w {
                wrong.push((a.p.beat, s, (a.verb, a.class), w));
            }
        }
    }
    assert!(checked > 20 && late > 10, "{ratio}: too few comparable actions ({checked}, {late})");
    assert!(
        wrong.is_empty(),
        "{ratio}: {} of {checked} live actions did not copy the studio action at their time: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(8)]
    );
}

/// GEN-10 at the 1:2 and 2:1 beat ratios (08 sec 4.1, 10 sec 7; SPEC-NOTES 95b). At 1:2 the
/// studio was tracked at twice the live rate, so a live bar is aligned to two studio bars: live
/// beat `k` is studio beat `2k` of the pair, and the second half of the live bar reads the second
/// studio bar. At 2:1 a live bar is half a studio bar: live beat `k` is studio beat `k / 2` of
/// that half.
#[test]
fn gen10_ratio_transfer_copies_the_same_point_in_time() {
    check_ratio_transfer("1:2", 240, 32, |bar, s| {
        let q = 2 * s;
        Some(if q < 16 { (2 * bar, q) } else { (2 * bar + 1, q - 16) })
    });
    check_ratio_transfer("2:1", 60, 32, |bar, s| {
        s.is_multiple_of(2).then_some((bar / 2, (bar as u32 % 2) * 8 + s / 2))
    });
}

/// Plans a studio song and a live take at 1:1 where sections `live_free` of the live structure
/// and `studio_free` of the studio one are free play, and checks that every live action on a
/// grid point copies the studio action at the same beat and subdivision. A free-play point's
/// `slot` counts its place in the free region and is not a position in the bar, so both sides
/// are read from beat and subdivision (10 sec 7; SPEC-NOTES 95c).
fn check_free_play_transfer(live_free: &[usize], studio_free: &[usize]) {
    use mpe_gen::plan::Planned;
    use mpe_gen::{make_plan, GenInput, Transfer};
    use serde_json::json;
    let p = physics();
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let params = GenParams::with(5, 0);
    let plan_of = |beats: &Value, st: &Value, tr: Option<&Transfer>| {
        let (bid, sid) = (beats["id"].as_str().unwrap().to_string(), st["id"].as_str().unwrap().to_string());
        let inp = GenInput {
            beats,
            beats_id: &bid,
            structure: st,
            structure_id: &sid,
            override_id: None,
            physics: &p,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
            transfer: tr,
        };
        let (plan_key, _) = mpe_gen::keys(&inp);
        make_plan(&inp, &plan_key)
    };
    let n = 128;
    let (sb, mut ss) = (synth_beats(120, n, 11, &[]), synth_structure(n, "ABCB", 2, studio_free));
    let (lb, mut ls) = (synth_beats(120, n, 12, &[]), synth_structure(n, "ABCB", 2, live_free));
    // distinct ids for the two structures (`synth_structure` keys them by size and labels only)
    for st in [&mut ss, &mut ls] {
        st["id"] = json!(mpe_core::content_id(&*st).unwrap());
    }
    let studio = plan_of(&sb, &ss, None);
    let pairs: Vec<Value> = (0..n / 4).map(|a| json!([a, a])).collect();
    let mut al = json!({"schema": "mpe.alignment/1", "kind": "version", "beat_ratio": "1:1", "bar_pairs": pairs});
    al["id"] = json!(mpe_core::content_id(&al).unwrap());
    let key = "sha256:".to_string() + &"6".repeat(64);
    let tr = Transfer {
        alignment: &al,
        alignment_id: al["id"].as_str().unwrap(),
        reference_level_key: &key,
        reference_plan: &studio,
        reference_structure: &ss,
    };
    let live = plan_of(&lb, &ls, Some(&tr));
    // (beat, quarter in the beat); a free-play point between beats has no grid position
    let pos = |a: &Planned, ticks: &[i64]| match a.p.sub {
        0 => (ticks.get(a.p.beat) == Some(&a.p.tick)).then_some((a.p.beat, 0)),
        _ => Some((a.p.beat, a.p.slot % 4)),
    };
    let at: std::collections::BTreeMap<_, _> =
        studio.actions.iter().filter_map(|a| Some((pos(a, &studio.beat_ticks)?, (a.verb, a.class)))).collect();
    let (mut checked, mut free, mut wrong) = (0, 0, Vec::new());
    for a in &live.actions {
        let Some(k) = pos(a, &live.beat_ticks) else { continue };
        let Some(&w) = at.get(&k) else { continue };
        checked += 1;
        free += usize::from(a.p.free || at_free(&studio, k.0));
        if (a.verb, a.class) != w {
            wrong.push((k, a.p.slot, (a.verb, a.class), w));
        }
    }
    assert!(checked > 20 && free > 4, "{live_free:?}/{studio_free:?}: too few comparable actions ({checked}, {free})");
    assert!(
        wrong.is_empty(),
        "{live_free:?}/{studio_free:?}: {} of {checked} live actions did not copy the studio action at their beat: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(8)]
    );
}

/// Whether the studio plan has a free-play action at `beat`.
fn at_free(plan: &mpe_gen::plan::Plan, beat: usize) -> bool {
    plan.actions.iter().any(|a| a.p.free && a.p.beat == beat)
}

/// GEN-10 with free play on one side of the alignment or both (10 sec 4.4, 10 sec 7).
#[test]
fn gen10_transfer_reads_free_play_positions_from_the_beat() {
    check_free_play_transfer(&[2], &[]);
    check_free_play_transfer(&[], &[2]);
    check_free_play_transfer(&[2], &[2]);
}

/// A downbeat index past the beats is dropped while still the full integer, so 2^32 + 1 cannot
/// wrap to beat 1 on wasm32 and the stand-in structure is the same on every target: here the
/// fallback of a bar every 4 beats (SPEC-NOTES 57ac).
#[test]
fn stand_in_structure_drops_downbeats_past_the_beats_on_every_target() {
    let mut b = synth_beats(120, 16, 5, &[]);
    b["downbeats"] = serde_json::json!([4_294_967_297u64]);
    let s = mpe_gen::synth::structure_from_beats(&b);
    let starts: Vec<i64> = s["bars"].as_array().unwrap().iter().map(|x| x["start_beat"].as_i64().unwrap()).collect();
    assert_eq!(starts, vec![0, 4, 8, 12]);
    b["downbeats"] = serde_json::json!([]);
    assert_eq!(mpe_gen::synth::structure_from_beats(&b)["id"], s["id"]);
}

/// Imported structure counts and indexes are bounded against the arrays they index while still
/// `u64`, because `as usize` truncates on 32-bit targets (2^32 would become 0 in wasm32). Each
/// huge value resolves exactly like the bounded one. A phrase of `u64::MAX` bars overflowed
/// `start_bar + bars` before.
#[test]
fn structure_counts_bounded_before_usize() {
    use mpe_gen::plan::{bounded, sections, Song};
    use serde_json::json;
    assert_eq!(bounded(1 << 32, 3), 3);
    assert_eq!(bounded(u64::MAX, 0), 0);
    assert_eq!(bounded(2, 5), 2);
    let b = synth_beats(120, 64, 1, &[]);
    let song = Song::from_beats(&b);
    // 16 bars of 4/4, 4 phrases of 4 bars, sections A (phrases 0, 1) and B (phrases 2, 3).
    let base = synth_structure(64, "AB", 2, &[]);
    let with = |path: &[&str], i: usize, v: Value| {
        let mut s = base.clone();
        s[path[0]][i][path[1]] = v;
        s
    };
    let secs = |s: &Value| format!("{:?}", sections(&song, s));
    let big = 1u64 << 32;
    let cases = [
        (["sections", "phrases"], 1, json!(big), json!(4)),
        (["sections", "phrases"], 1, json!(u64::MAX), json!(4)),
        (["sections", "start_phrase"], 1, json!(big + 2), json!(4)),
        (["phrases", "bars"], 3, json!(u64::MAX), json!(16)),
        (["phrases", "bars"], 3, json!(big), json!(16)),
        (["phrases", "start_bar"], 3, json!(big + 12), json!(16)),
        (["bars", "meter"], 0, json!(big), json!(130)),
        (["bars", "meter"], 0, json!(u64::MAX), json!(130)),
        (["bars", "meter"], 15, json!(big + 2), json!(130)),
        (["bars", "start_beat"], 15, json!(big + 60), json!(64)),
    ];
    for (path, i, huge, bound) in cases {
        let (a, c) = (with(&path, i, huge.clone()), with(&path, i, bound.clone()));
        assert_eq!(secs(&a), secs(&c), "{path:?}[{i}] = {huge} vs {bound}");
    }
    // The whole level too, where the bars feed the plan's metrical weights and intro run.
    for (path, i, huge, bound) in
        [(["bars", "meter"], 0, json!(big), json!(130)), (["phrases", "bars"], 3, json!(u64::MAX), json!(16))]
    {
        let a = try_gen(&b, &with(&path, i, huge), &physics()).value.unwrap();
        let c = try_gen(&b, &with(&path, i, bound), &physics()).value.unwrap();
        assert_eq!(a.level, c.level, "{path:?}[{i}]");
    }
    // A downbeat index of 2^32 marks no beat (it would wrap to beat 0 in wasm32).
    let mut b2 = b.clone();
    b2["downbeats"] = json!([big]);
    assert!(Song::from_beats(&b2).downbeat.iter().all(|&d| !d));
}

/// A valid slow-fall profile (`max_fall_tps = "0"` normalizes to one unit per tick) used to keep
/// every hold's full fall in the shared jump table, about 800 000 samples each (1.6 GB over 92
/// holds). The geometry search now keeps cut flights within the table's sample budget.
#[test]
fn slow_fall_jump_table_stays_small() {
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.max_fall_tps = "0".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    let rules = TileRules::default_for(&p.id());
    let params = GenParams::with(3, 0);
    // A 20-minute song: a 1-tick hold lands after about 326 s, so only a long song places jumps.
    let b = synth_beats(120, 2400, 1, &[]);
    let s = synth_structure(2400, "AB", 2, &[]);
    let pid = p.id();
    let inp = mpe_gen::GenInput {
        beats: &b,
        beats_id: "sha256:00",
        structure: &s,
        structure_id: "sha256:00",
        override_id: None,
        physics: &p,
        physics_id: &pid,
        rules: &rules,
        params: &params,
        check_softlocks: true,
        transfer: None,
    };
    let (plan_key, level_key) = mpe_gen::keys(&inp);
    let plan = mpe_gen::make_plan(&inp, &plan_key);
    let mf = mpe_gen::min_flight(&p);
    let diff = mpe_gen::difficulty(3);
    let mut geo = mpe_gen::geom::Geo::new(&p, &rules, diff, &params, &plan, &level_key, mf, mpe_gen::SPAWN_X);
    geo.build(&Default::default());
    let full = geo.table.full_hold as usize;
    let kept = geo.table.stored_samples();
    assert!(!plan.actions.is_empty() && kept > 0, "the table was never used, so this tests nothing");
    assert!(kept <= (full + 1) * mpe_physics::jump::TABLE_CUT_SAMPLES, "{kept} samples kept for {full} holds");
    assert!(kept <= mpe_physics::jump::MAX_TABLE_SAMPLES);
    let o = try_gen(&b, &s, &p);
    assert!(o.value.is_some(), "{:?}", o.diags);
}

/// 10 sec 3.4: consecutive actions in different rhythm groups are at least `Δmin` plus one beat
/// apart, also where a stronger point at a group's start displaced the group before's last action
/// (SPEC-NOTES 34d).
#[test]
fn group_break_holds_after_displacement() {
    use mpe_gen::plan::{plan, PlanInputs, Shape, Song};
    let mut checked = 0;
    for bpm in [60, 66, 72, 90, 120, 128, 150, 174] {
        for seed in 0..6u64 {
            let n = 128;
            let b = synth_beats(bpm, n, seed * 1000 + bpm as u64, &[]);
            let s = synth_structure(n, "ABAB", 2, &[]);
            let song = Song::from_beats(&b);
            for d in 1..=5u8 {
                let diff = mpe_gen::difficulty(d);
                let shape = Shape::unbound(&diff);
                let pl = plan(&PlanInputs {
                    song: &song,
                    structure: &s,
                    diff,
                    plan_key: "sha256:00",
                    shape,
                    transfer: None,
                });
                for w in pl.actions.windows(2) {
                    let (q, p) = (w[0].p, w[1].p);
                    let need =
                        if q.phrase != p.phrase { pl.min_spacing + song.beat_ticks(p.beat) } else { pl.min_spacing };
                    assert!(
                        p.tick - q.tick >= need,
                        "{bpm} BPM seed {seed} d{d}: actions at {} and {} are {} ticks apart, need {need}",
                        q.tick,
                        p.tick,
                        p.tick - q.tick
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 1000);
}

/// 10 sec 4.4, 12 sec 3: a free region inside a judged section gets a `free_play` zone around its
/// actions, and the section's other columns stay judged (SPEC-NOTES 34c).
#[test]
fn free_region_inside_judged_section_is_a_free_zone() {
    let n = 128;
    let b = synth_beats(120, n, 9, &[(100, 116)]);
    let s = synth_structure(n, "ABCB", 2, &[]);
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    for d in [2u8, 3, 4] {
        let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, 0));
        assert_eq!(o.report["passed"], true, "d{d}: {}", o.report["failures"]);
        let zones = o.level["zones"].as_array().unwrap();
        // Zones tile the level in order, each section's zones carry its metadata.
        let mut at = 0;
        for z in zones {
            assert_eq!(z["tx0"].as_i64().unwrap(), at, "d{d}: zones leave a hole or overlap");
            at = z["tx1"].as_i64().unwrap();
            let si = z["section"].as_u64().unwrap() as usize;
            assert_eq!(z["label"], o.plan.sections[si].label.as_str());
            assert_eq!(z["intensity"], o.plan.sections[si].intensity);
        }
        assert_eq!(at, o.level["grid"]["width"].as_i64().unwrap(), "d{d}: zones end at the level's width");
        let sections: Vec<u64> = zones.iter().map(|z| z["section"].as_u64().unwrap()).collect();
        assert_eq!(sections, [0, 1, 2, 3, 3, 3], "d{d}: section 3 splits around the free region");
        let flags: Vec<bool> = zones.iter().map(|z| z["free_play"] == true).collect();
        assert_eq!(flags, [false, false, false, false, true, false], "d{d}");
        let runner = mpe_gen::world::Runner::new(&p, o.plan.start_tick, mpe_gen::SPAWN_X);
        let mut free = 0;
        for a in &o.plan.actions {
            let c = runner.col(a.p.tick);
            let z = zones
                .iter()
                .find(|z| z["tx0"].as_i64().unwrap() <= c && c < z["tx1"].as_i64().unwrap())
                .unwrap_or_else(|| panic!("d{d}: action at column {c} is in no zone"));
            assert_eq!(z["free_play"] == true, a.p.free, "d{d}: action at tick {} in the wrong zone", a.p.tick);
            free += usize::from(a.p.free);
        }
        assert!(free > 0, "d{d}: the free region gets obstacles");
    }
}

/// An accepted profile whose jump rises for 2^24 ticks: refused with `GEN_PHYSICS_LIMIT` before
/// any table or plan is built, where the hold search used to run for hours (SPEC-NOTES 34e).
#[test]
fn gen_refuses_physics_past_the_hold_limit() {
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.gravity_up_tps2 = "0".into();
    spec.jump_height_tiles = "1000000000000".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    assert_eq!(mpe_physics::full_hold_ticks(&p), 16_777_216);
    let s = synth_structure(8, "A", 2, &[]);
    let b = synth_beats(120, 8, 1, &[]);
    let t = std::time::Instant::now();
    let o = try_gen(&b, &s, &p);
    assert!(o.value.is_none() && o.diags.iter().any(|d| d.code == "GEN_PHYSICS_LIMIT"), "{:?}", o.diags);
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    // A beatless song reaches the same check.
    let none = serde_json::json!({"schema": "mpe.beats/1", "audio": {"canonical_frames": 10 * 22050}, "beats": []});
    let o = try_gen(&none, &synth_structure(0, "", 1, &[]), &p);
    assert!(o.value.is_none() && o.diags.iter().any(|d| d.code == "GEN_PHYSICS_LIMIT"), "{:?}", o.diags);
    // Just inside the limit still builds.
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.gravity_up_tps2 = "10".into();
    spec.jump_height_tiles = "120".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    assert!(mpe_physics::full_hold_ticks(&p) <= mpe_gen::MAX_FULL_HOLD_TICKS);
    assert!(try_gen(&b, &s, &p).value.is_some());
}

/// An imported structure whose first two bars start on the same beat resolves a phrase with
/// no beats. With every free-play point in that phrase, splitting an overfull group took
/// `pb - 1` of 0 and panicked; empty phrases are now dropped.
#[test]
fn empty_imported_phrase_is_dropped() {
    let b = synth_beats(120, 64, 1, &[]);
    let s = serde_json::json!({
        "schema": "mpe.structure/1",
        "bars": [{"start_beat": 0, "meter": 4}, {"start_beat": 0, "meter": 4}, {"start_beat": 4, "meter": 4}],
        "phrases": [{"start_bar": 0, "bars": 1}, {"start_bar": 1, "bars": 2}],
        "sections": [{"label": "A", "label_index": 0, "repeat_index": 0, "intensity": 500,
                      "start_phrase": 0, "phrases": 2, "free_play": true}],
    });
    let song = mpe_gen::plan::Song::from_beats(&b);
    let (secs, _) = mpe_gen::plan::sections(&song, &s);
    assert!(secs.iter().all(|x| x.phrases.iter().all(|&(a, b)| b > a)), "{secs:?}");
    for d in 1..=5u8 {
        for salt in 0..4u32 {
            let o = gen_with(&b, &s, &physics(), &TileRules::default_for(&physics().id()), &GenParams::with(d, salt));
            assert!(o.level["actions"].is_array(), "d{d} salt {salt}");
        }
    }
}

/// The physics behind the buffered-press check (C6, SPEC-NOTES 34o): a press made 20 ticks before
/// the previous landing waits in the jump buffer and takes off on that landing with only what is
/// left of its hold, so a 25-tick hold flies as far as a 5-tick one. The window sweep alone runs
/// each jump from the ground and would count all 25 ticks.
#[test]
fn buffered_press_takes_off_on_the_landing_with_what_is_left_of_its_hold() {
    use mpe_gen::geom::{run_chain, run_jump, Probe, RunEnd};
    use mpe_physics::{Body, Tiles, U};
    struct Floor;
    impl Tiles for Floor {
        fn tile(&self, _tx: i64, ty: i64) -> u8 {
            if ty < mpe_gen::world::FLOOR_TY {
                mpe_core::grid::SOLID
            } else {
                0
            }
        }
        fn kill_y(&self) -> i64 {
            i64::MIN / 4
        }
    }
    let p = physics();
    assert!(p.jump_buffer_ticks >= 20, "{}", p.jump_buffer_ticks);
    let b0 = Body::new(mpe_gen::SPAWN_X, mpe_gen::world::FLOOR_TY * U, true);
    let landing = |end: RunEnd| match end {
        RunEnd::Landed { tick, .. } => tick,
        e => panic!("{e:?}"),
    };
    // flight of a press from the ground
    let flight = |hold: u32| landing(run_jump(&p, &Floor, b0, 0, 100, Probe { off: 0, hold })) - 100;
    let prev = (10, 40);
    let l = landing(run_jump(&p, &Floor, b0, 0, 10, Probe { off: 0, hold: 30 }));
    let chained = landing(run_chain(&p, &Floor, b0, 0, prev, l - 20, Probe { off: 0, hold: 25 }));
    assert_eq!(chained - l, flight(5));
    assert!(flight(5) < flight(25), "{} {}", flight(5), flight(25));
}

/// The buffered-press check with the fast, narrow runner the review reproduced the loss with
/// (20 tiles/s, a quarter-tile hitbox): every level verifies at every difficulty.
#[test]
fn levels_verify_with_buffered_presses_for_a_fast_narrow_runner() {
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.run_speed_tps = "20".into();
    spec.hitbox_w_tiles = "0.25".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    let rules = TileRules::default_for(&p.id());
    for (name, b, s) in sweep_set().into_iter().take(3) {
        for d in 1..=5u8 {
            for salt in 0..2u32 {
                let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, salt));
                assert_eq!(o.report["passed"], true, "{name} d{d} salt {salt}: {}", o.report["failures"]);
            }
        }
    }
}

/// A profile that takes 10 s to reach run speed on the ground and has no air control. The
/// golden runner `X(t)` keeps adding ground acceleration, but a body in the air does not, so an
/// action placed before the runner reaches run speed puts the terrain ahead of the player. No
/// action is placed before then, and every level verifies.
#[test]
fn no_action_before_the_runner_reaches_run_speed() {
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.run_speed_tps = "20".into();
    spec.ground_accel_tps2 = "2".into();
    spec.air_accel_tps2 = "0".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    let runner = mpe_gen::world::Runner::new(&p, 0, mpe_gen::SPAWN_X);
    let settle = runner.settle_ticks();
    assert!(settle > 2 * mpe_core::TICK_HZ, "{settle}");
    let rules = TileRules::default_for(&p.id());
    let b = synth_beats(120, 96, 1, &[]);
    let s = synth_structure(96, "AB", 2, &[]);
    let mut acts = 0;
    for d in [2u8, 4] {
        for salt in 0..2u32 {
            let o = gen_with(&b, &s, &p, &rules, &GenParams::with(d, salt));
            let start = o.level["start_tick"].as_i64().unwrap_or(0);
            for a in o.level["actions"].as_array().unwrap() {
                assert!(a["tick"].as_i64().unwrap() >= start + settle, "d{d} salt {salt}: {a}");
                acts += 1;
            }
            assert!(o.report["passed"].as_bool().unwrap_or(false), "d{d} salt {salt}: {}", o.report);
        }
    }
    assert!(acts > 0, "no actions, so this tests nothing");
}

/// GEN-10: a live level copies the studio level's actions as placed, not as planned (10 sec 7;
/// SPEC-NOTES 95d). Geometry can place a planned action with another verb or height class, as a
/// flat fallback, or not at all; the transfer copies only what the studio level holds.
#[test]
fn gen10_transfer_copies_the_placed_studio_actions() {
    use mpe_gen::{generate, make_plan, GenInput, Transfer};
    use serde_json::json;
    let p = physics();
    let pid = p.id();
    let rules = TileRules::default_for(&pid);
    let bars = 96;
    let (b, s) = (synth_beats(120, bars * 4, 11, &[]), synth_structure(bars * 4, "ABABCB", 1, &[]));
    let (bid, sid) = (b["id"].as_str().unwrap().to_string(), s["id"].as_str().unwrap().to_string());
    // A difficulty and seed where geometry changes some planned actions.
    let mut found = None;
    'search: for d in [5, 4, 3] {
        for seed in 0..12u32 {
            let params = GenParams::with(d, seed);
            let inp = GenInput {
                beats: &b,
                beats_id: &bid,
                structure: &s,
                structure_id: &sid,
                override_id: None,
                physics: &p,
                physics_id: &pid,
                rules: &rules,
                params: &params,
                check_softlocks: true,
                transfer: None,
            };
            let out = generate(&inp).value.unwrap();
            let placed = out.plan.placed.clone().unwrap();
            let changed = out
                .plan
                .actions
                .iter()
                .any(|a| !placed.iter().any(|x| x.p.tick == a.p.tick && (x.verb, x.class) == (a.verb, a.class)));
            if changed {
                found = Some((params, out));
                break 'search;
            }
        }
    }
    let (params, studio) = found.expect("no studio level where geometry changed a planned action");
    let pairs: Vec<Value> = (0..bars).map(|a| json!([a, a])).collect();
    let mut al = json!({"schema": "mpe.alignment/1", "kind": "version", "beat_ratio": "1:1", "bar_pairs": pairs});
    al["id"] = json!(mpe_core::content_id(&al).unwrap());
    let key = "sha256:".to_string() + &"6".repeat(64);
    let tr = Transfer {
        alignment: &al,
        alignment_id: al["id"].as_str().unwrap(),
        reference_level_key: &key,
        reference_plan: &studio.plan,
        reference_structure: &s,
    };
    // The live recording is the same music, so every studio point has a live point.
    let inp = GenInput {
        beats: &b,
        beats_id: &bid,
        structure: &s,
        structure_id: &sid,
        override_id: None,
        physics: &p,
        physics_id: &pid,
        rules: &rules,
        params: &params,
        check_softlocks: true,
        transfer: Some(&tr),
    };
    let (plan_key, _) = mpe_gen::keys(&inp);
    let live = make_plan(&inp, &plan_key);
    let placed: std::collections::BTreeMap<(usize, u32), _> = studio
        .plan
        .placed
        .as_ref()
        .unwrap()
        .iter()
        .map(|a| ((a.p.beat / 4, a.p.slot % 64), (a.verb, a.class)))
        .collect();
    let mut checked = 0;
    for a in &live.actions {
        if let Some(&w) = placed.get(&(a.p.beat / 4, a.p.slot % 64)) {
            checked += 1;
            assert_eq!((a.verb, a.class), w, "live action at beat {} copies the studio level's action", a.p.beat);
        }
    }
    assert!(checked > 20, "too few comparable actions ({checked})");
}

/// A slow-falling accepted profile (gravity 10 up and 5 down, a 120-tile jump: a full hold of
/// about 1 200 ticks) lands a full-hold jump some 3 000 ticks after the press. The sweep follows
/// it to the landing instead of stopping 600 ticks after the release (SPEC-NOTES 34q).
#[test]
fn a_slow_falling_jump_is_followed_to_its_landing() {
    use mpe_gen::geom::{flight_bound, run_jump, Probe, RunEnd};
    use mpe_physics::{Body, Tiles, U};
    struct Floor;
    impl Tiles for Floor {
        fn tile(&self, _tx: i64, ty: i64) -> u8 {
            if ty < mpe_gen::world::FLOOR_TY {
                mpe_core::grid::SOLID
            } else {
                0
            }
        }
        fn kill_y(&self) -> i64 {
            (mpe_gen::world::FLOOR_TY - 4) * U
        }
    }
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.gravity_up_tps2 = "10".into();
    spec.gravity_down_tps2 = "5".into();
    spec.jump_height_tiles = "120".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    let full = mpe_physics::full_hold_ticks(&p);
    assert!(full > 1000 && full < mpe_gen::MAX_FULL_HOLD_TICKS, "{full}");
    let b0 = Body::new(mpe_gen::SPAWN_X, mpe_gen::world::FLOOR_TY * U, true);
    match run_jump(&p, &Floor, b0, 0, 10, Probe { off: 0, hold: full }) {
        RunEnd::Landed { tick, ty, .. } => {
            assert_eq!(ty, mpe_gen::world::FLOOR_TY);
            assert!(tick - 10 > full as i64 + 600, "lands after the old cut-off: {tick}");
            assert!(tick - 10 <= full as i64 + flight_bound(&p, &Floor, &b0), "within the bound: {tick}");
        }
        e => panic!("{e:?}"),
    }
}

/// An imported `forgiveness_ms` of any size generates a level with a warning instead of
/// overflowing when it becomes ticks (SPEC-NOTES 34r).
#[test]
fn huge_forgiveness_values_are_bounded_not_an_overflow() {
    let p = physics();
    let rules = TileRules::default_for(&p.id());
    let (beats, structure) = (fixture("beats_click_120"), fixture("structure_ABABCB"));
    let pid = p.id();
    let run = |f: i64| {
        let mut params = GenParams::with(3, 0);
        params.forgiveness_ms = Some(f);
        let inp = mpe_gen::GenInput {
            beats: &beats,
            beats_id: "sha256:00",
            structure: &structure,
            structure_id: "sha256:00",
            override_id: None,
            physics: &p,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
            transfer: None,
        };
        mpe_gen::generate(&inp)
    };
    for f in [i64::MAX, i64::MIN, mpe_gen::MAX_FORGIVENESS_MS + 1, -1] {
        let out = run(f);
        assert!(out.diags.iter().any(|d| d.code == "GEN_PARAM_UNUSUAL"), "{f}: {:?}", out.diags);
        assert!(out.value.is_some(), "{f}: {:?}", out.diags);
    }
    let ok = run(120);
    assert!(!ok.diags.iter().any(|d| d.code == "GEN_PARAM_UNUSUAL"), "{:?}", ok.diags);
}

/// With `gravity_release_mult` 0 the release gravity is 1, far weaker than the held gravity, so a
/// one-tick press keeps rising long past the full hold. The sweep follows it to its landing
/// (SPEC-NOTES 34s).
#[test]
fn a_jump_with_weak_release_gravity_is_followed_to_its_landing() {
    use mpe_gen::geom::{flight_bound, run_jump, Probe, RunEnd};
    use mpe_physics::{Body, Tiles, U};
    struct Floor;
    impl Tiles for Floor {
        fn tile(&self, _tx: i64, ty: i64) -> u8 {
            if ty < mpe_gen::world::FLOOR_TY {
                mpe_core::grid::SOLID
            } else {
                0
            }
        }
        fn kill_y(&self) -> i64 {
            (mpe_gen::world::FLOOR_TY - 4) * U
        }
    }
    let mut spec = mpe_physics::PhysicsSpec::default_spec();
    spec.gravity_release_mult = "0".into();
    let p = mpe_physics::normalize(&spec).value.unwrap();
    assert!(p.gravity_release < p.gravity_up, "{} {}", p.gravity_release, p.gravity_up);
    let full = mpe_physics::full_hold_ticks(&p) as i64;
    let b0 = Body::new(mpe_gen::SPAWN_X, mpe_gen::world::FLOOR_TY * U, true);
    match run_jump(&p, &Floor, b0, 0, 10, Probe { off: 0, hold: 1 }) {
        RunEnd::Landed { tick, ty, .. } => {
            assert_eq!(ty, mpe_gen::world::FLOOR_TY);
            assert!(tick - 11 > 600.max(full), "lands after the old cut-off: {tick}");
            assert!(tick - 11 <= flight_bound(&p, &Floor, &b0), "within the bound: {tick}");
        }
        e => panic!("{e:?}"),
    }
}
