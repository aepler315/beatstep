# 07. Perceptual fingerprinting

Crate: `mpe-fingerprint`. Inputs: `CanonicalAudio` (and `BeatArtifact` for version features). Outputs: `FingerprintArtifact`, `MatchResult`, `VersionFeatures`.

## 1. What fingerprints are for in this game

| Use | Question answered | Method |
|---|---|---|
| Share import | "Is the friend's file the same recording as the sharer's?" and "by how many samples are they offset?" | Landmark fingerprint match + offset refinement (sec 2–6) |
| Local library | "Have I already analyzed this song (in a different file)?" | Same, against a local index |
| Speed drift | "Is this a sped-up or slowed copy (tape, vinyl, 50/60 Hz transfer)?" | Slope of matched landmark times (sec 6.2) |
| Live vs studio | "Is this a different performance of the same song?" | Version features (sec 8), then alignment (08) |

Two identity levels, kept separate on purpose: **recording identity** (same master, any encode) is robust and cheap with landmarks [lit: wang2003; haitsma2002; cano2005]; **version identity** (same composition, different performance) needs tempo- and key-invariant features [lit: serra2008; yesiler2020].

## 2. Front end

1. Decimate canonical audio by 2 to 11 025 Hz with a fixed 63-tap half-band FIR (Kaiser β = 8.6 design as 05 sec 2.3 with `L/M = 1/2`).
2. STFT `N = 1024`, `HOP = 256` (23.2 ms, 43.07 fps), Hann, magnitude; keep bins 1..511 (10.8 Hz..5.5 kHz).
3. `Y(t, f) = ln(1 + 100·|X(t, f)|)`.

## 3. Peaks

`(t, f)` is a peak when:

- `Y(t, f)` is the strict maximum over the neighborhood `|Δt| ≤ 10`, `|Δf| ≤ 12` (equal values: earliest `t`, then lowest `f` wins);
- `Y(t, f) ≥ μ(t) + 1.5·s(t)` where `μ, s` are the mean and standard deviation of `Y` over frames `[t−64, t+64]` and all bins;
- at most 32 peaks per 43 frames (about 1 s); keep the largest `Y`, earliest on ties.

## 4. Landmark hashes

Pair each anchor peak `(t1, f1)` with up to `F = 6` target peaks `(t2, f2)` in the zone `t2 − t1 ∈ [2, 63]`, `|f2 − f1| ≤ 127`, nearest in time first (then lowest `f2`). Pairing peaks into constellations is the Shazam landmark idea [lit: wang2003].

```
hash = (f1 & 0x1FF) << 15 | (f2 & 0x1FF) << 6 | (t2 − t1)      // 9 + 9 + 6 = 24 bits, upper 8 bits 0
record = (hash: u32, t1: u32)
```

`FingerprintArtifact.packed` = records sorted by `(hash, t1)`, each written as two little-endian `u32`, base64. Typical density: 32 peaks/s × 6 ≈ 190 records/s, so ≈ 45 000 records (360 KB raw) for 4 minutes.

**Excerpt** (for share files): keep records whose `t1` falls in three windows of 12 s starting at 15 %, 50 % and 80 % of the song (clamped to the song), ≈ 7 000 records, ≈ 56 KB raw before compression. `windows` lists them in fingerprint frames; the same windows in onset-envelope frames are exactly twice those bounds (512 vs 256 canonical samples per frame), and `onset_excerpt` holds the envelope over them (sec 6.3).

## 5. Index

Local index (IndexedDB): map `hash → [(song_id, t1)]`. Build by inserting every record. Lookup cost is one map hit per query record.

## 6. Matching

### 6.1 Coarse match

For a query `Q` against a candidate `D`:

```
for (h, tq) in Q:  for (td) in D[h]:  H_D[td − tq] += 1
score(D)  = max over Δ of (H_D[Δ−1] + H_D[Δ] + H_D[Δ+1])
offset(D) = argmax Δ (smallest Δ on ties)
```

Accept the best candidate `D*` when `score ≥ 20` and `score ≥ 3 × second_best_score` and `score ≥ 0.02 × |Q|` **[design; tune with FP-03/04]**. `confidence = quantize_permille(score / (0.05·|Q|), 0, 1)`.

### 6.2 Speed estimate

Collect matched pairs `(tq, td)` with `td − tq` within ±40 frames of the coarse offset; fit `td = a·tq + c` by least squares in `f64` (ascending order). `speed_ppm = round((a − 1)·10⁶)`. If `|speed_ppm| > 2000`, re-run the coarse histogram with `tq` rescaled by `a` and repeat the fit once. Values beyond ±20 % are reported but the match is marked `warning FP_LARGE_SPEED_CHANGE`.

### 6.3 Offset refinement

Coarse offset resolution is one fingerprint frame: 256 samples at 11 025 Hz = 23.2 ms = 512 canonical samples, so `coarse_offset_samples = 512·Δ`.

Refinement uses onset envelopes, because the recipient of a share never has the sharer's audio. Every `FingerprintArtifact` excerpt carries `onset_excerpt`: the onset envelope `O` (05 sec 4, 86.13 fps) inside the excerpt windows, quantized `u8 = clamp(round(O·170), 0, 255)`. To refine:

1. Compute `O` on the query's canonical audio.
2. For each excerpt window, cross-correlate (zero-mean, left-to-right sums in `f64`) over lags within ±3 envelope frames of the coarse offset; sum the three windows' correlation curves.
3. Take the best integer lag and a parabolic sub-frame offset; `offset_samples = round_half_even(lag · 256)`.

Expected precision is about ±1 ms on re-encodes **[speculative; verified by FP-05]**, well inside the scoring windows (12). When both files are local (library dedupe), a final cross-correlation of raw canonical PCM over ±64 samples MAY sharpen it to the sample.

### 6.4 Result

`MatchResult { matched, candidate, score, second_score, offset_samples, speed_ppm, confidence }`.

## 7. Use in share import (summary; full flow in 13 sec 6)

1. Recipient picks their own audio file; ingest + `fingerprint()`.
2. Match against the share's excerpt. If matched with `|speed_ppm| ≤ 500`: map the shared beat times into the recipient's file by `s' = s − offset` and play; the level itself is regenerated from the shared AnalysisBundle and is bit-identical.
3. If matched with larger speed change: build an `AlignmentArtifact` of kind `recording` with a linear time map (08 sec 3) and use it for playback timing.
4. If not matched: offer version matching (sec 8) and, failing that, "play your own analysis of this file instead" with `warning FP_NO_MATCH`. Never block.

## 8. Version features and version identification

Different performances differ in tempo, key, arrangement and length, which breaks landmarks. Beat-synchronous chroma removes tempo; circular shifting removes key [lit: serra2008].

### 8.1 Features (per beat)

- `chroma`: mean frame chroma over the beat (05 sec 3, tuning-corrected), L2-normalized, quantized `round(x·255)` to `u8`.
- `timbre`: MFCC 1..12 of the mean log-mel over the beat, z-scored over the song, `clamp(round(z·32), −127, 127)` as `i8`.
- `energy`: beat RMS dB rank percentile scaled to `u8`.

### 8.2 Key alignment: optimal transposition index

```
g_X = Σ_beats chroma_X (12-vector, normalized)
OTI(X, Y) = argmax_k  g_X · rotate(g_Y, k),   k ∈ 0..11     (smallest k on ties)
```

as used for cover song identification [lit: serra2008]. Report as signed semitones in −6..+5.

### 8.3 Version score

Bar-level sequences (mean of beat features per bar after rotating `Y`'s chroma by OTI), binary cross-recurrence `C(i, j) = 1` if `j` is among the 10 % nearest bars of `i` in `Y` **and** `i` is among the 10 % nearest of `j` in `X`, then Smith–Waterman local alignment over `C` with match +1, mismatch −0.9, gap open −0.7, gap extend −0.3 **[design, after the Qmax idea in lit: serra2008]**. Normalize the best local score by `min(len_X, len_Y)`.

Decision: version match if normalized score ≥ 0.25 **[design; tune with FP-07]**. Then call `align(kind: "version")` (08).

A learned embedding [lit: yesiler2020] would scale better to large libraries; it is out of scope for v1 because the local library is small. Recorded in 17.

## 9. Privacy and law

- Fingerprints and features are not audio and cannot be played back; share files carry no audio.
- The landmark method resembles published industrial systems. Whether any patents on these methods are still in force has **not been checked** for this spec; check before any commercial release (17).

## 10. Diagnostics

`FP_NO_MATCH` warning · `FP_WEAK_MATCH` warning (matched with confidence < 400) · `FP_LARGE_SPEED_CHANGE` warning · `FP_VERSION_MATCH` info · `FP_TOO_SHORT` warning (query < 5 s of audio).

## 11. Benchmarks and tests

Targets: 14 sec 5.4. Tests: FP-01..09.
