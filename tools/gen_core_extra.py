"""Extra core vectors computed by the spec's Python reference and exact rational arithmetic.

Writes corpus/vectors/core_extra.json (CORE-02, CORE-03, CORE-06). CI regenerates and diffs it,
so the committed file always matches spec/reference/detcore.py.
Run: python3 -I tools/gen_core_extra.py
"""
import json
import os
import random
import sys
from fractions import Fraction

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "spec", "reference"))
from detcore import parse_decimal, round_div, sample_to_tick  # noqa: E402

SR, TICK_HZ = 22050, 240


def nearest_half_up(fr):
    # floor(x + 1/2) computed exactly
    return (fr + Fraction(1, 2)).__floor__()


def main():
    rng = random.Random(20261208)
    # CORE-02: 40 cases covering every sign combination, exact halves and large values.
    rd = []
    for n, d in [(5, 2), (-5, 2), (7, 3), (-7, 3), (1, 3), (-1, 3), (1, 2), (-1, 2), (0, 7), (3, 2), (-3, 2),
                 (2, 4), (-2, 4), (6, 4), (-6, 4), (10**15 + 5, 10), (-(10**15 + 5), 10), (9, 9), (-9, 9), (1, 1)]:
        rd.append([n, d, round_div(n, d)])
    while len(rd) < 40:
        n = rng.randint(-10**12, 10**12)
        d = rng.randint(1, 10**6)
        rd.append([n, d, round_div(n, d)])

    decimals_ok = ["8", "8.0", "0.000001", "-3.5", "+2", "120", "0.75", "1.5", "007.250", "-0"]
    decimals_bad = ["1e3", "8.", ".5", "0.0000001", "", "-", "+", "1.2.3", "abc", "1,5", "--1", "0x10"]
    ok = []
    for s in decimals_ok:
        n, d = parse_decimal(s)
        ok.append([s, n, d])
    # CORE-03 and common.schema.json#/$defs/decimal reject these. The Python reference is more lenient
    # for "8." and ".5" (it accepts them); the engine follows CORE-03 and the schema. See docs/SPEC-NOTES.md.
    import re
    pattern = re.compile(r"^[+-]?[0-9]+(\.[0-9]{1,6})?$")
    reference_lenient = []
    for s in decimals_bad:
        assert not pattern.match(s), s
        try:
            parse_decimal(s)
            reference_lenient.append(s)
        except ValueError:
            pass
    for s in decimals_ok:
        assert pattern.match(s), s

    times = []
    for _ in range(2000):
        s = rng.choice([rng.randint(0, 200), rng.randint(0, 10**7), rng.randint(0, 2**40)])
        t = rng.randint(0, 2**30)
        p = rng.randint(1, 200000)
        exp_tick = nearest_half_up(Fraction(s * TICK_HZ, SR))
        assert exp_tick == sample_to_tick(s)
        times.append([s, exp_tick,
                      t, nearest_half_up(Fraction(t * SR, TICK_HZ)),
                      nearest_half_up(Fraction(s * 1_000_000, SR)),
                      p, round_div(60_000 * SR, p)])
    out = {
        "round_div_40": rd,
        "parse_decimal_ok": ok,
        "parse_decimal_bad": decimals_bad,
        "parse_decimal_reference_lenient": reference_lenient,
        "times": {"columns": ["sample", "sample_to_tick", "tick", "tick_to_sample", "sample_to_us",
                              "period", "bpm_milli"], "rows": times},
    }
    path = os.path.join(ROOT, "corpus", "vectors", "core_extra.json")
    with open(path, "w") as f:
        json.dump(out, f, separators=(",", ":"), sort_keys=True)
        f.write("\n")
    print("wrote", os.path.relpath(path, ROOT))


if __name__ == "__main__":
    main()
