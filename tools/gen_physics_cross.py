"""PHY-10: random profiles, levels and input scripts, simulated by spec/reference/physics_ref.py.

Each case is generated from Pcg32(9000 + i, 77) by a procedure mirrored exactly in
crates/mpe-physics/tests/phy_cross.rs, so the committed file only holds the expected results.
Writes corpus/vectors/physics_cross.json. Run: python3 -I tools/gen_physics_cross.py
"""
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "spec", "reference"))
from detcore import Pcg32, content_id, jcs, sha256_hex  # noqa: E402
import physics_ref as ph  # noqa: E402

CASES = 1000
TICKS = 400


def make_case(i):
    r = Pcg32(9000 + i, 77)
    spec = {
        "run_speed_tps": "%d.%d" % (r.below(20) + 1, r.below(10)),
        "ground_accel_tps2": "%d" % (r.below(200) + 1),
        "ground_decel_tps2": "%d" % (r.below(200) + 1),
        "air_accel_tps2": "%d.%d" % (r.below(150) + 1, r.below(10)),
        "gravity_up_tps2": "%d" % (r.below(150) + 10),
        "gravity_down_tps2": "%d" % (r.below(150) + 10),
        "gravity_release_mult": "%d.%d" % (r.below(5) + 1, r.below(10)),
        "jump_height_tiles": "%d.%02d" % (r.below(7) + 1, r.below(100)),
        "max_fall_tps": "%d" % (r.below(50) + 5),
        "coyote_ms": "%d" % r.below(200),
        "jump_buffer_ms": "%d" % r.below(250),
        "air_jumps": r.below(3),
        "hitbox_w_tiles": "0.%d" % (r.below(9) + 1),
        "hitbox_h_tiles": "%d.%d" % (r.below(2) + 1, r.below(10)),
    }
    occupied = set()
    solid, oneway, hazard = set(), set(), set()
    for tx in range(-5, 60):
        k = r.below(10)
        if k == 0:
            continue
        (oneway if k == 1 else solid).add((tx, -1))
        occupied.add((tx, -1))
    for _ in range(30):
        tx = r.below(60) - 5
        ty = r.below(8)
        kind = r.below(3)
        if (tx, ty) in occupied or (0 <= tx <= 3 and 0 <= ty <= 3):
            continue
        occupied.add((tx, ty))
        (solid, oneway, hazard)[kind].add((tx, ty))
    inputs = []
    while len(inputs) < TICKS:
        n = r.below(40) + 1
        left = r.below(4) == 0
        right = r.below(3) != 0
        jump = r.below(3) == 0
        inputs.extend([(left, right, jump)] * n)
    return spec, solid, oneway, hazard, inputs[:TICKS]


def run_case(i):
    spec, solid, oneway, hazard, inputs = make_case(i)
    p = ph.normalize(spec)
    w = ph.World(solid=solid, oneway=oneway, hazard=hazard)
    b = ph.Body(1 * ph.U, 0, grounded=True)
    trace = []
    for t, (left, right, jump) in enumerate(inputs):
        ph.step(b, p, w, left, right, jump)
        trace.append([t] + b.snapshot() + [1 if b.dead else 0])
    return {"profile_id": content_id(p), "trace_sha256": sha256_hex(jcs(trace)), "final": trace[-1]}


def main():
    out = {"cases": CASES, "ticks": TICKS, "results": [run_case(i) for i in range(CASES)]}
    path = os.path.join(ROOT, "corpus", "vectors", "physics_cross.json")
    with open(path, "w") as f:
        json.dump(out, f, separators=(",", ":"))
        f.write("\n")
    print("wrote", os.path.relpath(path, ROOT))


if __name__ == "__main__":
    main()
