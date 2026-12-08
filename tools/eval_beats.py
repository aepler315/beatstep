#!/usr/bin/env python3
"""BEAT-01..08 on the synthetic pulse corpus (spec 14 sec 2.1, 15 sec BEAT).

Metric definitions follow mir_eval [raffel2014] (beat F-measure with a ±70 ms window,
reference and estimate trimmed to t >= 5 s as mir_eval.beat.evaluate does), implemented here
with the standard library only so the harness needs no extra installs.

Usage: python3 tools/eval_beats.py <pulse dir> [--cli target/release/mpe-cli] [--gate] [--json out]
"""
import json
import os
import subprocess
import sys
from collections import Counter

SR = 22050
WIN = 0.070


def match(ref, est, win):
    """Maximum matching of two sorted time lists within ±win (greedy is optimal on a line)."""
    pairs = []
    i = j = 0
    while i < len(ref) and j < len(est):
        d = est[j] - ref[i]
        if abs(d) <= win:
            pairs.append((ref[i], est[j]))
            i += 1
            j += 1
        elif d < 0:
            j += 1
        else:
            i += 1
    return pairs


def fmeasure(ref, est, win=WIN, trim=5.0):
    ref = [t for t in ref if t >= trim]
    est = [t for t in est if t >= trim]
    if not ref and not est:
        return 1.0, []
    if not ref or not est:
        return 0.0, []
    m = match(ref, est, win)
    p, r = len(m) / len(est), len(m) / len(ref)
    return (0.0 if p + r == 0 else 2 * p * r / (p + r)), m


def overlap(a, b):
    tot = 0
    for x0, x1 in a:
        for y0, y1 in b:
            tot += max(0, min(x1, y1) - max(x0, y0))
    return tot


def span_f(ref, est):
    lr = sum(b - a for a, b in ref)
    le = sum(b - a for a, b in est)
    if lr == 0 and le == 0:
        return 1.0
    if lr == 0 or le == 0:
        return 0.0
    o = overlap(ref, est)
    p, r = o / le, o / lr
    return 0.0 if p + r == 0 else 2 * p * r / (p + r)


def median(x):
    s = sorted(x)
    if not s:
        return float("nan")
    n = len(s)
    return s[n // 2] if n % 2 else 0.5 * (s[n // 2 - 1] + s[n // 2])


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    d = sys.argv[1]
    cli = "target/release/mpe-cli"
    if "--cli" in sys.argv:
        cli = sys.argv[sys.argv.index("--cli") + 1]
    index = json.load(open(os.path.join(d, "index.json")))
    rows = []
    for item in index:
        truth = json.load(open(os.path.join(d, item["truth"])))
        out = subprocess.run([cli, "analyze", os.path.join(d, item["wav"])], capture_output=True, text=True)
        if out.returncode != 0:
            print(out.stderr, file=sys.stderr)
            sys.exit(f"analyze failed on {item['name']}")
        a = json.loads(out.stdout)
        ref = [b / SR for b in truth["beats"]]
        est = [b / SR for b in a["beats"]]
        f, m = fmeasure(ref, est)
        errs = [(e - r) * 1000 for r, e in m]
        rd = [ref[i] for i in truth["downbeats"]]
        ed = [est[i] for i in a["downbeats"] if i < len(est)]
        fd, _ = fmeasure(rd, ed)
        gaps = Counter(y - x for x, y in zip(a["downbeats"], a["downbeats"][1:]))
        meter = gaps.most_common(1)[0][0] if gaps else 0
        row = {
            "name": item["name"], "tags": item["tags"], "F": f, "down_F": fd,
            "median_abs_ms": median([abs(e) for e in errs]), "mean_err_ms": (sum(errs) / len(errs)) if errs else float("nan"),
            "tempo_bpm": a["tempo_bpm_milli"] / 1000, "meter": meter, "truth_meter": truth["meter"],
            "n_est": len(est), "n_ref": len(ref),
        }
        spec = truth["spec"]
        if "truth_bpm" in spec:
            row["truth_bpm"] = spec["truth_bpm"]
        if spec.get("tempo") == "step":
            st = spec["lead_in"] + spec["step_at"]
            ibi = 60.0 / min(spec["bpm"], spec["bpm2"])
            near = [r for r in ref if abs(r - st) <= 2 * ibi]
            row["step_max_err_ms"] = max((min(abs(e - r) for e in est) * 1000 for r in near), default=float("nan"))
        if truth["free_regions"]:
            fr = [(x / SR, y / SR) for x, y in truth["free_regions"]]
            efr = [(x / SR, y / SR) for x, y in a["free_regions"]]
            row["free_F"] = span_f(fr, efr)
            row["beats_in_gap"] = sum(1 for e in est for (x, y) in fr if x + WIN < e < y - WIN)
        rows.append(row)
        print(f"{row['name']:<18} F={f:.3f} dF={fd:.3f} med={row['median_abs_ms']:.1f}ms mean={row['mean_err_ms']:+.1f}ms "
              f"bpm={row['tempo_bpm']:.1f} meter={meter}/{truth['meter']}"
              + (f" step={row['step_max_err_ms']:.1f}ms" if "step_max_err_ms" in row else "")
              + (f" freeF={row['free_F']:.2f} inGap={row['beats_in_gap']}" if "free_F" in row else ""), file=sys.stderr)

    def tagged(t):
        return [r for r in rows if t in r["tags"]]

    gates = []

    def gate(name, ok, detail):
        gates.append({"test": name, "pass": bool(ok), "detail": detail})

    for t, thr in [("BEAT-01", 0.98), ("BEAT-02", 0.95), ("BEAT-03", 0.95)]:
        rs = tagged(t)
        worst = min(rs, key=lambda r: r["F"])
        gate(t, all(r["F"] >= thr for r in rs), f"min beat F {worst['F']:.3f} ({worst['name']}), target >= {thr}")
    rs = tagged("BEAT-04")
    errs = [abs(r["tempo_bpm"] / r["truth_bpm"] - 1) for r in rs]
    gate("BEAT-04", all(e <= 0.04 for e in errs), "tempo errors " + ", ".join(f"{r['name']} {r['tempo_bpm']:.1f}" for r in rs))
    rs = tagged("BEAT-05")
    med = median([r["median_abs_ms"] for r in rs])
    gate("BEAT-05", med <= 3.0, f"median of per-track median errors {med:.2f} ms, target <= 3")
    rs = tagged("BEAT-06")
    worst = max(r["step_max_err_ms"] for r in rs)
    gate("BEAT-06", worst <= 20.0, f"max error near the step {worst:.1f} ms, target <= 20")
    rs = tagged("BEAT-07")
    gate("BEAT-07", all(r["free_F"] >= 0.9 and r["beats_in_gap"] == 0 for r in rs),
         "; ".join(f"{r['name']} F {r['free_F']:.2f}, {r['beats_in_gap']} beats in gap" for r in rs))
    rs = tagged("BEAT-08")
    mdf = min(r["down_F"] for r in rs)
    meters_ok = sum(1 for r in rs if r["meter"] == r["truth_meter"]) / len(rs)
    gate("BEAT-08", all(r["down_F"] >= 0.9 for r in rs) and meters_ok >= 0.9,
         f"min downbeat F {mdf:.3f}, meter correct {meters_ok:.0%} (targets 0.9 and 90 %)")
    for g in gates:
        print(f"{'PASS' if g['pass'] else 'FAIL'} {g['test']}: {g['detail']}")
    if "--json" in sys.argv:
        json.dump({"rows": rows, "gates": gates}, open(sys.argv[sys.argv.index("--json") + 1], "w"), indent=1)
    if "--gate" in sys.argv and not all(g["pass"] for g in gates):
        sys.exit(1)


if __name__ == "__main__":
    main()
