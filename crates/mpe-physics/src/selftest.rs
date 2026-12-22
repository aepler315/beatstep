//! Determinism fingerprints for the physics crate, shared by the native CLI and the wasm build.

use crate::jump::JumpTable;
use crate::profile::default_profile;
use crate::reach::{build_graph, ReachParams};
use crate::sim::{step, Body, GridWorld, Input};
use crate::U;
use mpe_core::grid::{Grid, ONE_WAY, SOLID};
use mpe_core::{content_id, Pcg32};
use serde_json::{json, Value};

/// A fixed test level: floor with gaps, raised platforms and one-ways.
pub fn sample_grid() -> Grid {
    let mut g = Grid::new(120, 12, -2);
    let mut r = Pcg32::new(1234, 5);
    for c in 0..120i64 {
        if !(c % 17 >= 13 && c > 10) {
            g.set(c, -1, SOLID);
            g.set(c, -2, SOLID);
        }
    }
    for k in 0..10 {
        let c = 8 + k * 11 + r.below(4) as i64;
        let ty = 1 + r.below(3) as i64;
        for d in 0..4 {
            if c + d < 120 {
                g.set(c + d, ty, if k % 3 == 0 { ONE_WAY } else { SOLID });
            }
        }
    }
    g
}

pub fn physics_lines() -> Vec<(String, String)> {
    let p = default_profile();
    let mut out = vec![("physics.default_profile".to_string(), p.id())];
    let mut table = JumpTable::new(&p, 8);
    let mut rows = Vec::new();
    for h in [0u32, 1, 10, 30, 60, 92] {
        let tr = table.get(h);
        rows.push(Value::Array(tr.iter().map(|s| json!([s.dx, s.dy, s.vy])).collect()));
    }
    out.push(("physics.jump_table".into(), content_id(&Value::Array(rows)).unwrap()));

    let g = sample_grid();
    let w = GridWorld::new(&g);
    let mut b = Body::new(U, 0, true);
    let mut r = Pcg32::new(99, 1);
    let mut trace = Vec::new();
    for t in 0..5000i64 {
        let inp = Input { left: r.below(8) == 0, right: r.below(4) != 0, jump: r.below(5) == 0 };
        step(&mut b, &p, &w, inp);
        if b.dead {
            b = Body::new(U, 0, true);
        }
        let s = b.snapshot();
        trace.push(json!([t, s[0], s[1], s[2], s[3], s[4]]));
    }
    out.push(("physics.grid_trace".into(), content_id(&Value::Array(trace)).unwrap()));

    let graph = build_graph(&g, &p, &ReachParams::default());
    let segs: Vec<Value> = graph.segments.iter().map(|s| json!([s.ty, s.c0, s.c1])).collect();
    let adj: Vec<Value> = graph.adj.iter().map(|a| json!(a)).collect();
    let lethal: Vec<bool> = graph.lethal_exit.clone();
    out.push((
        "physics.reach_graph".into(),
        content_id(&json!({"segments": segs, "adj": adj, "lethal": lethal})).unwrap(),
    ));
    out
}
