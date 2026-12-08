"""Regenerate ../vectors/*.json. Run: cd reference && python3 -I make_vectors.py"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from detcore import Pcg32, content_id, derive_seed, jcs, sha256_hex, sample_to_tick, round_div  # noqa: E402
import physics_ref as ph  # noqa: E402

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "vectors")


def dump(name, obj):
    with open(os.path.join(OUT, name), "w") as f:
        json.dump(obj, f, indent=1, sort_keys=True)
        f.write("\n")


def pcg_vectors():
    rng = Pcg32(42, 54)
    first = [rng.next_u32() for _ in range(6)]
    rng2 = Pcg32(42, 54)
    below = [rng2.below(10) for _ in range(10)]
    rng3 = Pcg32(7, 11)
    weighted = [rng3.weighted([1, 0, 3, 6]) for _ in range(10)]
    rng4 = Pcg32(1, 1)
    shuffled = rng4.shuffle(list(range(10)))
    key = sha256_hex(b"example level key")
    seeds = [list(derive_seed(key, "gen/motif", i)) for i in range(3)]
    return {
        "pcg32_seed_42_54_first6": first,
        "pcg32_seed_42_54_below10_x10": below,
        "pcg32_seed_7_11_weighted_1_0_3_6_x10": weighted,
        "pcg32_seed_1_1_shuffle_0to9": shuffled,
        "derive_seed": {"level_key_hex": key, "domain": "gen/motif", "results_index_0_1_2": seeds},
    }


def canon_vectors():
    obj = {"b": [3, 1, 2], "a": {"z": True, "y": None}, "é": "x", "A": -5}
    return {
        "input_python_repr": repr(obj),
        "jcs_utf8": jcs(obj).decode("utf-8"),
        "content_id": content_id(obj),
        "sample_to_tick": [[s, sample_to_tick(s)] for s in [0, 45, 46, 91, 92, 22050, 1102500]],
        "round_div": [[n, d, round_div(n, d)] for n, d in [(5, 2), (-5, 2), (7, 3), (-7, 3), (1, 3)]],
    }


def physics_vectors():
    p = ph.normalize(ph.DEFAULT_SPEC)
    hmax = ph.full_hold_ticks(p)
    full = ph.free_flight(p, hmax)
    tap = ph.free_flight(p, 1)
    apex_full = max(y for _, y, _ in full)
    apex_tap = max(y for _, y, _ in tap)
    land0_full = ph.landing_tick(full, 0)
    land0_tap = ph.landing_tick(tap, 0)
    solves = {}
    for bpm in (90, 120, 150, 180):
        # flight target: one beat minus 4 ticks of ground time
        beat_ticks = round_div(60 * ph.R, bpm)
        tgt = beat_ticks - 4
        solves[str(bpm)] = {"beat_ticks": beat_ticks, "flight_target": tgt,
                            "hold_dy_land": list(ph.solve_beat_jump(p, tgt))}
        tgt2 = 2 * beat_ticks - 4
        solves[str(bpm) + "_two_beats"] = {"flight_target": tgt2,
                                           "hold_dy_land": list(ph.solve_beat_jump(p, tgt2))}

    # Golden trace on a tiny level: floor tx 0..19 at row -1, gap tx 20..23, floor tx 24..60 at row 0
    solid = {(tx, -1) for tx in range(0, 20)} | {(tx, 0) for tx in range(24, 61)}
    w = ph.World(solid=solid)
    b = ph.Body(2 * ph.U, 0, grounded=True)
    trace = []
    jump_tick, hold = 520, 92
    for t in range(900):
        held = jump_tick <= t < jump_tick + hold
        ph.step(b, p, w, False, True, held)
        trace.append([t] + b.snapshot() + [1 if b.dead else 0])
    final = trace[-1]
    # Takeoff window: every jump tick (hold 92) in 300..700 that survives 900 ticks
    survive = []
    for jt in range(300, 701):
        w2 = ph.World(solid=solid)
        b2 = ph.Body(2 * ph.U, 0, grounded=True)
        for t in range(900):
            ph.step(b2, p, w2, False, True, jt <= t < jt + 92)
        if not b2.dead:
            survive.append(jt)
    return {
        "default_spec": ph.DEFAULT_SPEC,
        "default_profile": p,
        "full_hold_ticks": hmax,
        "apex_units_full_hold": apex_full,
        "apex_units_tap": apex_tap,
        "landing_tick_same_height_full_hold": land0_full,
        "landing_tick_same_height_tap": land0_tap,
        "beat_jump_solves": solves,
        "golden_trace": {
            "level": "solid (tx,-1) tx=0..19; solid (tx,0) tx=24..60; start x=2 tiles y=0; hold right; jump held ticks 520..611",
            "ticks": 900,
            "final_row": final,
            "trace_sha256": sha256_hex(jcs(trace)),
            "takeoff_window_hold92": [min(survive), max(survive), len(survive)],
        },
    }


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    dump("detcore.json", {**pcg_vectors(), **canon_vectors()})
    dump("physics.json", physics_vectors())
    print("ok")
