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

/// The fast softlock check gives the same list as the full graph, with and without a softlock.
#[test]
fn softlocks_fast_matches_full_graph() {
    use mpe_physics::reach::softlocks_fast;
    use mpe_physics::U;
    let p = mpe_physics::default_profile();
    let params = ReachParams::default();
    let check = |g: &Grid, spawn: (i64, i64), goal: (i64, i64)| {
        let full = build_graph(g, &p, &params);
        let s = full.segment_of(spawn.0, spawn.1, &p).unwrap();
        let gl = full.segment_of(goal.0, goal.1, &p).unwrap();
        let want: Vec<_> = full.softlocks(s, gl).into_iter().map(|i| full.segments[i]).collect();
        let got = softlocks_fast(g, &p, &params, spawn, goal).unwrap();
        assert_eq!(got, want);
        want
    };
    // Ground with a high-walled pit: floor at row 0, walls 6 tiles up. Falling in is a softlock.
    let mut g = Grid::new(40, 14, 0);
    for c in 0..40 {
        g.set(c, 0, SOLID);
        if !(15..=20).contains(&c) {
            for ty in 1..3 {
                g.set(c, ty, SOLID);
            }
        }
    }
    for ty in 3..9 {
        g.set(14, ty, SOLID);
        g.set(21, ty, SOLID);
    }
    // Make the top of the walls standable and the run to them flat.
    for c in 0..14 {
        for ty in 3..9 {
            g.set(c, ty, SOLID);
        }
    }
    for c in 22..40 {
        for ty in 3..9 {
            g.set(c, ty, SOLID);
        }
    }
    let locks = check(&g, (U, 9), (38 * U, 9));
    assert!(!locks.is_empty(), "the pit should be a softlock");
    // A plain floor has none.
    let mut flat = Grid::new(30, 8, 0);
    for c in 0..30 {
        flat.set(c, 0, SOLID);
    }
    assert!(check(&flat, (U, 1), (28 * U, 1)).is_empty());
}

#[test]
fn pit_that_can_jump_to_a_lethal_ledge_is_not_a_softlock() {
    // Five-column pit with 3-tile walls; outside the walls is the void. The pit floor never reaches
    // the goal, but the player can jump onto a wall top and fall off it to die and respawn
    // (09 sec 6.3, 10 G4), so the pit floor is not a softlock.
    let p = default_profile();
    let mut g = Grid::new(40, 12, -4);
    floor(&mut g, 10, 14, -1); // pit floor, standing at ty 0
    for ty in -1..=2 {
        for c in [8, 9, 15, 16] {
            g.set(c, ty, SOLID); // walls, wall tops standing at ty 3
        }
    }
    floor(&mut g, 34, 39, 5); // unreachable goal platform far to the right
    let graph = build_graph(&g, &p, &ReachParams::default());
    let pit = graph.segments.iter().position(|s| s.c0 == 10 && s.ty == 0).expect("pit floor");
    let left = graph.segments.iter().position(|s| s.c0 == 8 && s.ty == 3).expect("left wall top");
    let goal = graph.segments.iter().position(|s| s.c0 == 34).expect("goal");
    assert!(graph.adj[pit].contains(&left), "pit -> wall top edge: {:?}", graph.adj);
    assert!(!graph.lethal_exit[pit]);
    assert!(graph.lethal_exit[left]);
    assert!(graph.softlocks(pit, goal).is_empty(), "{:?}", graph.softlocks(pit, goal));
}
