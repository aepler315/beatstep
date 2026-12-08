//! Reachability graph and softlock detection (spec 09 sec 6).

use mpe_core::grid::{Grid, HAZARD, SOLID};
use mpe_physics::default_profile;
use mpe_physics::reach::{build_graph, standing_segments, ReachParams};

fn floor(g: &mut Grid, c0: i64, c1: i64, ty: i64) {
    for c in c0..=c1 {
        g.set(c, ty, SOLID);
    }
}

#[test]
fn segments_and_jumpable_gap() {
    let p = default_profile();
    let mut g = Grid::new(40, 10, -2);
    floor(&mut g, 0, 9, -1);
    floor(&mut g, 13, 25, -1); // 3-tile gap, easily jumpable
    floor(&mut g, 28, 33, 1); // raised platform 2 tiles up
    let segs = standing_segments(&g, &p);
    assert_eq!(segs.len(), 3, "{segs:?}");
    let graph = build_graph(&g, &p, &ReachParams::default());
    let a = graph.segments.iter().position(|s| s.c0 == 0).unwrap();
    let b = graph.segments.iter().position(|s| s.c0 == 13).unwrap();
    let c = graph.segments.iter().position(|s| s.c0 == 28).unwrap();
    assert!(graph.adj[a].contains(&b), "gap jump a->b");
    assert!(graph.adj[b].contains(&a), "gap jump b->a");
    assert!(graph.adj[b].contains(&c), "rise b->c");
    assert!(graph.adj[c].contains(&b), "drop c->b");
    assert!(graph.softlocks(a, c).is_empty());
}

#[test]
fn unjumpable_gap_has_no_edge() {
    let p = default_profile();
    let mut g = Grid::new(40, 10, -2);
    floor(&mut g, 0, 5, -1);
    floor(&mut g, 20, 30, -1); // 14-tile gap: far beyond a 5.6-tile jump
    let graph = build_graph(&g, &p, &ReachParams::default());
    assert!(graph.adj.iter().all(|a| a.is_empty()), "{:?}", graph.adj);
    // Walking off into the void is lethal, so neither segment is a softlock.
    assert!(graph.lethal_exit.iter().all(|&l| l));
}

#[test]
fn enclosed_pit_is_a_softlock() {
    let p = default_profile();
    let mut g = Grid::new(40, 14, -2);
    floor(&mut g, 0, 39, -1);
    // A pit at columns 10..14 whose walls are 8 tiles tall: you can drop in but never jump out.
    for ty in -1..8 {
        g.set(9, ty, SOLID);
        g.set(15, ty, SOLID);
    }
    for c in 10..=14 {
        g.set(c, -1, 0);
        g.set(c, -2, SOLID);
    }
    // Make the pit reachable from the left by a ledge above the left wall.
    floor(&mut g, 0, 9, 7);
    let graph = build_graph(&g, &p, &ReachParams::default());
    let spawn = graph.segments.iter().position(|s| s.c0 == 0 && s.ty == 8).expect("spawn ledge");
    let goal = graph.segments.iter().position(|s| s.c0 == 16 && s.ty == 0).expect("goal floor");
    let pit = graph.segments.iter().position(|s| s.c0 == 10 && s.ty == -1).expect("pit floor");
    let locks = graph.softlocks(spawn, goal);
    assert!(locks.contains(&pit), "pit should be a softlock: {locks:?} adj {:?}", graph.adj);
}

#[test]
fn hazard_pit_is_lethal_not_softlock() {
    let p = default_profile();
    let mut g = Grid::new(30, 10, -2);
    floor(&mut g, 0, 9, -1);
    floor(&mut g, 18, 29, -1);
    for c in 10..=17 {
        g.set(c, -2, HAZARD);
    }
    let graph = build_graph(&g, &p, &ReachParams::default());
    assert!(graph.lethal_exit.iter().all(|&l| l));
}
