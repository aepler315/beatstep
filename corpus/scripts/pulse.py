#!/usr/bin/env python3
"""Synthetic pulse tracks with exact beats (spec 14 sec 2.1).

Each track is rendered from a seed and a spec; only this script and the seeds are committed.
Output: <out>/<name>.wav (16-bit PCM) and <out>/<name>.truth.json with beat and downbeat
sample times at 22050 Hz, meter, free regions and tags. Rendering uses only basic float
operations (detmath.py) and a seeded Mersenne Twister, so the WAV bytes are the same on
every platform.

Usage: python3 corpus/scripts/pulse.py <out dir> [--set gates|determinism|all]
"""
import array
import hashlib
import json
import os
import random
import sys
import wave

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import detmath as dm  # noqa: E402

CANON = 22050

ACCENTS = {
    2: [1.0, 0.45],
    3: [1.0, 0.45, 0.45],
    4: [1.0, 0.45, 0.7, 0.45],
    5: [1.0, 0.45, 0.45, 0.7, 0.45],          # 3+2
    6: [1.0, 0.4, 0.4, 0.7, 0.4, 0.4],       # 6/8 counted in eighths
    7: [1.0, 0.4, 0.7, 0.4, 0.7, 0.4, 0.4],  # 2+2+3
}


def beat_times(spec):
    """Beat times in seconds (before the lead-in), following the tempo curve."""
    kind = spec["tempo"]
    dur = spec["seconds"]
    t = 0.0
    out = []
    i = 0
    while t < dur:
        out.append(t)
        if kind == "const" or kind == "swing":
            bpm = spec["bpm"]
        elif kind == "ramp":
            bpm = spec["bpm"] + (spec["bpm2"] - spec["bpm"]) * (t / dur)
        elif kind == "step":
            bpm = spec["bpm"] if t < spec["step_at"] else spec["bpm2"]
        elif kind == "rubato":
            bpm = spec["bpm"] * (1.0 + 0.05 * dm.sin(dm.TWO_PI * t / spec["rubato_period"]))
        else:
            raise ValueError(kind)
        t += 60.0 / bpm
        i += 1
    return out


class Buf:
    def __init__(self, rate, seconds):
        self.rate = rate
        self.x = array.array("d", bytes(8 * int(rate * seconds + rate)))

    def add_osc(self, t0, freq, amp, decay, length, harmonics=1):
        r = self.rate
        s0 = int(t0 * r)
        n = int(length * r)
        k_env = dm.exp(-1.0 / (decay * r))
        x = self.x
        for h in range(1, harmonics + 1):
            w = dm.TWO_PI * freq * h / r
            if freq * h > r / 2 * 0.9:
                break
            cw, sw = dm.cos(w), dm.sin(w)
            c, s = 1.0, 0.0
            env = amp / h
            # 2 ms attack so the pluck has a clear onset without a click, and a 10 ms
            # release so cutting the note off does not click either
            att = max(1, int(0.002 * r))
            rel = max(1, int(0.010 * r))
            for i in range(n):
                j = s0 + i
                if j >= len(x):
                    break
                g = env * (i / att if i < att else 1.0) * min(1.0, (n - i) / rel)
                if j >= 0:
                    x[j] += g * s
                c, s = c * cw - s * sw, s * cw + c * sw
                env *= k_env

    def add_noise(self, t0, amp, decay, length, rng, highpass=False):
        r = self.rate
        s0 = int(t0 * r)
        n = int(length * r)
        k_env = dm.exp(-1.0 / (decay * r))
        env = amp
        prev = 0.0
        x = self.x
        rel = max(1, int(0.010 * r))
        for i in range(n):
            j = s0 + i
            if j >= len(x):
                break
            v = rng.random() * 2.0 - 1.0
            if highpass:
                v, prev = v - prev, v
            if j >= 0:
                x[j] += env * v * min(1.0, (n - i) / rel)
            env *= k_env


def render(spec):
    rng = random.Random(spec["seed"])
    rate = spec["rate"]
    lead = spec["lead_in"]
    times = beat_times(spec)
    meter = spec["meter"]
    acc = ACCENTS[meter]
    gap = spec.get("gap")  # [start, end] seconds in beat time
    total = lead + spec["seconds"] + 1.0
    buf = Buf(rate, total)
    content = spec["content"]
    keep = []
    for i, t in enumerate(times):
        if gap and gap[0] <= t < gap[1]:
            continue
        keep.append(i)
        a = acc[i % meter]
        T = lead + t
        if content == "click":
            buf.add_osc(T, 1000.0, 0.7 * a + 0.1, 0.012, 0.06)
        elif content == "kit":
            pos = i % meter
            if acc[pos] >= 0.7:
                buf.add_osc(T, 55.0 if pos == 0 else 65.0, 0.9 * a, 0.09, 0.3, harmonics=3)
            else:
                buf.add_noise(T, 0.35, 0.05, 0.15, rng)
                buf.add_osc(T, 190.0, 0.2, 0.04, 0.1)
            # hats on eighths, swung on swing tracks
            nxt = times[i + 1] if i + 1 < len(times) else t + (t - times[i - 1] if i else 0.5)
            sw = spec.get("swing", 0.5)
            for off in (0.0, sw):
                buf.add_noise(lead + t + off * (nxt - t), 0.12, 0.012, 0.04, rng, highpass=True)
        elif content == "bass":
            notes = spec["bassline"]
            f = notes[(i // meter) % len(notes)]
            buf.add_osc(T, f, 0.35 + 0.35 * a, 0.18, 0.45, harmonics=6)
        else:
            raise ValueError(content)
    if spec.get("noise_db") is not None:
        amp = dm.db_to_amp(spec["noise_db"])
        x = buf.x
        r = rng.random
        for j in range(len(x)):
            x[j] += amp * (r() * 2.0 - 1.0)
    # pad / drone across the gap for "beatless pad" gaps
    if gap and spec.get("gap_kind") == "pad":
        g0, g1 = lead + gap[0], lead + gap[1]
        for f in (220.0, 277.18, 329.63):
            _pad(buf, g0, g1, f, 0.08)
    peak = max(abs(v) for v in buf.x) or 1.0
    scale = 0.8 * 32767.0 / peak
    pcm = array.array("h", [int(round(v * scale)) for v in buf.x])
    beats = [round((lead + times[i]) * CANON) for i in keep]
    down = [k for k, i in enumerate(keep) if i % meter == 0]
    free = []
    if gap:
        free.append([round((lead + gap[0]) * CANON), round((lead + gap[1]) * CANON)])
    return pcm, rate, beats, down, free


def _pad(buf, t0, t1, f, amp):
    """Sustained tone with slow 0.3 s fades: no onsets."""
    r = buf.rate
    s0, s1 = int(t0 * r), int(t1 * r)
    w = dm.TWO_PI * f / r
    cw, sw = dm.cos(w), dm.sin(w)
    c, s = 1.0, 0.0
    fade = int(0.3 * r)
    n = s1 - s0
    for i in range(n):
        g = amp * min(1.0, i / fade, (n - i) / fade)
        buf.x[s0 + i] += g * s
        c, s = c * cw - s * sw, s * cw + c * sw


def write(out, name, spec):
    pcm, rate, beats, down, free = render(spec)
    path = os.path.join(out, name + ".wav")
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(pcm.tobytes())
    data = open(path, "rb").read()
    truth = {
        "name": name,
        "spec": spec,
        "wav_sha256": hashlib.sha256(data).hexdigest(),
        "beats": beats,
        "downbeats": down,
        "meter": spec["meter"],
        "free_regions": free,
        "tags": spec["tags"],
    }
    with open(os.path.join(out, name + ".truth.json"), "w") as f:
        json.dump(truth, f, indent=1)
    return truth


def specs(which):
    """The corpus sets. 'gates' feeds BEAT-01..08; 'determinism' is the audio part of the
    determinism manifest (short tracks across rates and contents)."""
    out = []
    seed = 1000

    def add(name, **kw):
        nonlocal seed
        seed += 1
        base = dict(seed=seed, rate=22050, lead_in=1.0, seconds=30.0, meter=4, content="click",
                    tempo="const", bpm=120.0, noise_db=None, tags=[])
        base.update(kw)
        out.append((name, base))

    if which in ("gates", "all"):
        contents = ["click", "kit", "bass"]
        rates = [22050, 44100, 48000]
        for k, bpm in enumerate([60, 72, 85, 97, 110, 120, 128, 140, 155, 170, 185, 200]):
            add(f"const_{bpm}", bpm=float(bpm), content=contents[k % 3], rate=rates[k % 3],
                lead_in=[0.0, 1.5, 3.0][k % 3], noise_db=[None, -40.0, -30.0, -20.0][k % 4],
                bassline=[55.0, 73.42, 61.74, 49.0], tags=["BEAT-01", "BEAT-05"])
        add("ramp_90_150", tempo="ramp", bpm=90.0, bpm2=150.0, content="kit", seconds=40.0, tags=["BEAT-02"])
        add("ramp_160_110", tempo="ramp", bpm=160.0, bpm2=110.0, content="click", rate=44100, seconds=40.0, tags=["BEAT-02"])
        add("step_100_130", tempo="step", bpm=100.0, bpm2=130.0, step_at=18.0, content="kit", seconds=36.0, tags=["BEAT-02", "BEAT-06"])
        add("step_140_115", tempo="step", bpm=140.0, bpm2=115.0, step_at=15.0, content="bass", seconds=32.0,
            bassline=[55.0, 61.74], tags=["BEAT-02", "BEAT-06"])
        add("rubato_96", tempo="rubato", bpm=96.0, rubato_period=8.0, content="click", seconds=40.0, tags=["BEAT-03"])
        add("rubato_124", tempo="rubato", bpm=124.0, rubato_period=6.0, content="kit", rate=48000, seconds=40.0, tags=["BEAT-03"])
        add("swing_110_60", tempo="swing", bpm=110.0, swing=0.60, content="kit", tags=["BEAT-03"])
        add("swing_132_67", tempo="swing", bpm=132.0, swing=0.67, content="kit", noise_db=-35.0, tags=["BEAT-03"])
        add("octave_70", bpm=70.0, content="kit", tags=["BEAT-04"], truth_bpm=70.0)
        add("octave_140", bpm=140.0, content="kit", tags=["BEAT-04"], truth_bpm=140.0)
        add("gap_silent_118", bpm=118.0, content="kit", seconds=40.0, gap=[14.0, 21.0], tags=["BEAT-07"])
        add("gap_pad_104", bpm=104.0, content="click", seconds=40.0, gap=[12.0, 22.0], gap_kind="pad", tags=["BEAT-07"])
        add("gap_silent_150", bpm=150.0, content="bass", seconds=36.0, gap=[10.0, 13.0], bassline=[55.0], tags=["BEAT-07"])
        for m, bpm in [(2, 120.0), (3, 132.0), (4, 112.0), (5, 140.0), (6, 168.0), (7, 160.0)]:
            for c in ("click", "kit"):
                add(f"meter_{m}_{c}", meter=m, bpm=bpm, content=c, seconds=36.0, tags=["BEAT-08"])
    if which in ("determinism", "all"):
        add("det_click_44k", bpm=123.0, rate=44100, seconds=12.0)
        add("det_kit_48k", bpm=97.0, rate=48000, content="kit", seconds=12.0, noise_db=-30.0)
        add("det_bass_22k", bpm=141.0, content="bass", seconds=12.0, bassline=[55.0, 82.41])
        add("det_gap_32k", bpm=110.0, rate=32000, content="kit", seconds=16.0, gap=[5.0, 10.0])
    return out


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    out = sys.argv[1]
    which = "all"
    if "--set" in sys.argv:
        which = sys.argv[sys.argv.index("--set") + 1]
    os.makedirs(out, exist_ok=True)
    index = []
    for name, spec in specs(which):
        t = write(out, name, spec)
        index.append({"name": name, "wav": name + ".wav", "truth": name + ".truth.json",
                      "sha256": t["wav_sha256"], "tags": spec["tags"]})
        print(f"{name}: {len(t['beats'])} beats, sha256 {t['wav_sha256'][:12]}", file=sys.stderr)
    with open(os.path.join(out, "index.json"), "w") as f:
        json.dump(index, f, indent=1)


if __name__ == "__main__":
    main()
