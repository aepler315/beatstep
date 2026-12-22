"""Generate the hand-built fixtures in corpus/fixtures (spec 01 sec 7) so modules can be built in parallel.

beats_click_120.json   constant 120 BPM, 4/4, 192 beats (48 bars), no lead-in
beats_ramp_90_150.json linear tempo ramp 90 -> 150 BPM over 128 beats, 4/4
structure_ABABCB.json  structure over beats_click_120: 6 sections x 2 phrases x 4 bars
physics_default.json   PhysicsProfile of the default spec (= spec/vectors/physics.json)

Ids are computed with the spec's reference content_id. Run: python3 -I tools/make_fixtures.py
"""
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "spec", "reference"))
from detcore import content_id, sha256_hex, round_div  # noqa: E402

SR = 22050
OUT = os.path.join(ROOT, "corpus", "fixtures")
VERS = {"ingest": "fixture-synth/1.0.0", "beat": "fixture-synth/1.0.0"}


def with_id(obj):
    obj = dict(obj)
    obj.pop("id", None)
    obj["id"] = content_id(obj)
    return obj


def beat_artifact(name, beats, meter=4, tempo_bpm_milli=None, tail=SR):
    n = len(beats)
    periods = [beats[i + 1] - beats[i] for i in range(n - 1)]
    if tempo_bpm_milli is None:
        med = sorted(periods)[len(periods) // 2]
        tempo_bpm_milli = round_div(60_000 * SR, med)
    # Downbeat accent pattern: strong on beat 1, medium on 3, light otherwise.
    intensity = [[900, 450, 650, 450][i % 4] if meter == 4 else (900 if i % meter == 0 else 450) for i in range(n)]
    return with_id({
        "schema": "mpe.beats/1",
        "tier": "classic",
        "versions": VERS,
        "audio": {"file_sha256": "sha256:" + sha256_hex(("synthetic:" + name).encode()),
                  "canonical_frames": beats[-1] + tail},
        "tempo_bpm_milli": tempo_bpm_milli,
        "tempo_candidates": [[tempo_bpm_milli, 900], [tempo_bpm_milli * 2, 60], [tempo_bpm_milli // 2, 40]],
        "beats": beats,
        "beat_confidence": [1000] * n,
        "beat_intensity": intensity,
        "downbeats": list(range(0, n, meter)),
        "onsets": [[b, intensity[i]] for i, b in enumerate(beats)],
        "free_regions": [],
        "quality": {"mean_confidence": 1000, "tempo_cv_permille": 0, "half_double_ambiguity": 50},
        "diagnostics": [],
    })


def click_120():
    return beat_artifact("click_120", [i * 11025 for i in range(192)], tempo_bpm_milli=120_000)


def ramp_90_150():
    # Tempo rises linearly per beat index: bpm_i = 90 + 60 * i / 127; beat i+1 = beat i + 60*SR/bpm_i (exact rational, rounded).
    from fractions import Fraction
    t = Fraction(0)
    beats = []
    for i in range(128):
        beats.append(int(t + Fraction(1, 2)))
        bpm = Fraction(90) + Fraction(60 * i, 127)
        t += Fraction(60 * SR) / bpm
    return beat_artifact("ramp_90_150", beats, tempo_bpm_milli=120_000)


def structure_ababcb(beats_art):
    labels = ["A", "B", "A", "B", "C", "B"]
    label_index = {"A": 0, "B": 1, "C": 2}
    intensity = {"A": 420, "B": 780, "C": 560}
    function = {"A": "verse", "B": "chorus", "C": "bridge"}
    seen = {}
    sections = []
    for s, lab in enumerate(labels):
        rep = seen.get(lab, 0)
        seen[lab] = rep + 1
        sections.append({
            "start_phrase": s * 2, "phrases": 2, "label": lab, "label_index": label_index[lab],
            "repeat_index": rep, "function_guess": function[lab], "intensity": intensity[lab],
            "boundary_strength": 1000 if s == 0 else (850 if lab != labels[s - 1] else 400),
        })
    return with_id({
        "schema": "mpe.structure/1",
        "beats_id": beats_art["id"],
        "version": "fixture-synth/1.0.0",
        "bars": [{"start_beat": b * 4, "meter": 4} for b in range(48)],
        "phrases": [{"start_bar": p * 4, "bars": 4} for p in range(12)],
        "sections": sections,
        "label_similarity": [[1000, 220, 310], [220, 1000, 260], [310, 260, 1000]],
        "diagnostics": [],
    })


def physics_default():
    with open(os.path.join(ROOT, "spec", "vectors", "physics.json")) as f:
        vec = json.load(f)
    prof = dict(vec["default_profile"])
    prof.update({"schema": "mpe.physics/1", "units_per_tile": 65536, "tick_hz": 240})
    return with_id(prof)


def main():
    os.makedirs(OUT, exist_ok=True)
    click = click_120()
    items = {
        "beats_click_120.json": click,
        "beats_ramp_90_150.json": ramp_90_150(),
        "structure_ABABCB.json": structure_ababcb(click),
        "physics_default.json": physics_default(),
    }
    for name, obj in items.items():
        n = len(obj.get("beats", []))
        if n:
            assert n == len(obj["beat_confidence"]) == len(obj["beat_intensity"])
            assert all(obj["beats"][i] < obj["beats"][i + 1] for i in range(n - 1))
        with open(os.path.join(OUT, name), "w") as f:
            json.dump(obj, f, indent=1, sort_keys=True, ensure_ascii=False)
            f.write("\n")
        print(name, obj["id"])


if __name__ == "__main__":
    main()
