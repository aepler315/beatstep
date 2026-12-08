# 08. Alignment: encode to encode, and live to studio

Crate: `mpe-align`. Output: `AlignmentArtifact` (monotone time map plus bar correspondence).

## 1. Two problems, one artifact

| Kind | Example | What differs | Method |
|---|---|---|---|
| `recording` | the friend's 128 kbps MP3 vs the sharer's FLAC; a vinyl rip running 0.3 % fast | offset, small constant or slowly varying speed | fingerprint match (07) → linear map; optional banded DTW for nonlinear drift (sec 3) |
| `version` | a live take vs the studio track | tempo (often drifting), key or tuning, intro/outro, crowd noise, extra or missing bars and phrases (long solo, skipped verse) | **BAHA**, bar-anchored hierarchical alignment (sec 4) |

Why alignment matters to the game:

1. **Same level feel across versions.** A live version's level reuses the studio level's motif choices wherever bars correspond, so the two levels feel like the same level, stretched to the live tempo, with fresh content only where the live band played something new (10 sec 7).
2. **Share playback timing.** A recipient's file with speed drift still lines up with the shared beat grid.
3. **Tilesets with song-specific art** keyed to the studio sections map onto the live sections through the label correspondence.

## 2. Inputs

```
AlignInput { beats: BeatArtifact, structure: StructureArtifact, features: VersionFeatures, fp: Option<FingerprintArtifact> }
```

## 3. Recording alignment

1. Run 07 sec 6 to get `offset_samples` and `speed_ppm`.
2. Linear map `s_B = (1 + speed_ppm·10⁻⁶) · s_A + offset_samples`, emitted as anchors at every beat of A, rounded half-even, kept only inside B's duration.
3. Nonlinear drift check: split A into 30 s blocks and re-measure offset per block (07 sec 6.3 against B's own envelope). If any block deviates from the linear map by more than 10 ms, replace the map by DTW on onset envelopes with a Sakoe–Chiba band of ±0.5 s around the linear map [lit: sakoe1978], run coarse-to-fine as in multiscale synchronization [lit: muller2006; salvador2007] and emit anchors at A's beats. `info ALN_NONLINEAR_DRIFT`.

`bar_pairs` is the identity on bars covered by both.

## 4. Version alignment: BAHA (original)

**Insight.** Once both recordings are cut into beats and bars, tempo differences disappear: a bar is a bar at any tempo. What remains between a live take and a studio take is an **edit** problem over bar sequences (bars inserted, deleted, repeated) plus a key shift. Classic audio-to-audio DTW over frames [lit: dixon2005match; ewert2009] solves the harder general case; for game purposes alignment at bar granularity with sequence-alignment gaps is more robust to long inserted solos and crowd noise, and is cheaper.

### 4.1 Beat level ratio

Tracking can lock to different metrical levels in the two recordings. For `r ∈ {1:1, 1:2, 2:1}`, rescale B's beat grid conceptually (for 1:2, B's beats are taken every other beat starting at the phase with better alignment score; for 2:1, B's bars are split in half). Run sec 4.2–4.4 for each and keep the best normalized score. If two ratios score within 2 %, prefer `1:1`.

### 4.2 Bar features

Per bar: mean of the beat-level version features (07 sec 8) over the bar, with B's chroma rotated by `OTI(A, B)` (07 sec 8.2):

```
sim(i, j) = 0.6·cos(chroma_A[i], rot(chroma_B[j])) + 0.25·cos(timbre_A[i], timbre_B[j]) + 0.15·(1 − |energy_A[i] − energy_B[j]| / 255)
c(i, j)   = 1 − sim(i, j)          ∈ [0, 1]
```

### 4.3 Semi-global alignment with affine, phrase-aware gaps

Gotoh's affine-gap recurrence [lit: gotoh1982] (global alignment in the Needleman–Wunsch family [lit: needleman1970]) with free end gaps so intros, applause and fade-outs cost nothing:

```
M[i][j] = c(i, j) + min(M[i−1][j−1], X[i−1][j−1], Y[i−1][j−1])        // bar i of A matches bar j of B
X[i][j] = min(M[i−1][j] + go, X[i−1][j] + ge)                            // A bar i unmatched (deleted in B)
Y[i][j] = min(M[i][j−1] + go, Y[i][j−1] + ge)                            // B bar j unmatched (inserted in B)
go = 1.2, ge = 0.15                                                       [design]
```

Boundary: first row and column cost 0 (free leading gaps); the answer is the minimum over the last row and last column (free trailing gaps).

**Phrase-aware gaps (original).** Bands insert or skip whole phrases (an extra chorus, a solo), so a gap shaped like a phrase should be cheaper than scattered single-bar gaps. Add two states `PX`, `PY` for phrase gaps in A and in B. `PX` may be entered only at a phrase start of A, with cost `go − 0.3`, extended with `ge` per bar, and left only at a phrase end of A (and `PY` likewise on B's phrases):

```
PX[i][j] = min( M[i−1][j] + go − 0.3   if bar i starts a phrase of A,
                PX[i−1][j] + ge )
M[i][j] also takes PX[i−1][j−1] and PY[i−1][j−1] as predecessors, but only if bar i−1 (resp. j−1) ends a phrase
```

Ties in `min`: prefer `M`, then `X`, then `Y`, then `PX`, then `PY`. Implement with `f32` costs summed in index order; the traceback is deterministic.

Normalized score: `score = 1 − (total cost of matched bars) / (number of matched bars)` in permille; `coverage_a`, `coverage_b` = matched bars / total bars.

### 4.4 Beat correspondence within matched bars

- Equal meters: pair beats by position in the bar.
- Different meters (a 4-bar against a 3-bar after a pickup error): DTW over the beats of the two bars with cost `1 − cos(chroma)` and steps (1,1), (1,0), (0,1) equal weight; each pair becomes an anchor.

Anchors `(s_A, s_B)` are emitted for every paired beat. They are strictly increasing in both coordinates because bar matches are monotone; any pair that is not (degenerate DTW) is dropped.

### 4.5 Section label correspondence

For each label `λ_A`, the B label it maps to is the majority label among B bars matched to bars of `λ_A` (ties: smallest label index). Stored in the artifact's diagnostics as `info ALN_LABEL_MAP` with the mapping; consumers read the mapping from `bar_pairs` directly.

### 4.6 Acceptance thresholds

`score ≥ 500` and `coverage_a ≥ 500` → good alignment. Otherwise the artifact is still emitted with `warning ALN_WEAK` and the generator treats unmatched regions as new material. Never block.

## 5. Time map semantics

`time_map` anchors `(a_i, b_i)` with `a` and `b` strictly increasing. `map_A→B(s)` = linear interpolation between neighboring anchors; outside the anchor range, extrapolate with the slope of the nearest 8 anchors. `map_B→A` is the inverse (anchors swapped). Both are integer: `b = b_i + round_div((s − a_i)·(b_{i+1} − b_i), a_{i+1} − a_i)`.

## 6. Pseudocode

```
fn align(A, B, kind) -> AlignmentArtifact:
  if kind == recording:
     m = match_fp(A.fp, index_of(B.fp)); anchors = linear_anchors(A.beats, m)
     if drift_detected(A, B, anchors): anchors = banded_dtw_on_onsets(A, B, anchors)
     return artifact(recording, anchors, identity_bars)
  k = oti(A.features, B.features)
  best = None
  for r in [1:1, 1:2, 2:1]:
     FA, FB = bar_features(A, k), bar_features(rescale(B, r), 0)
     C = 1 - sim(FA, FB)
     pairs, cost = gotoh_semiglobal_with_phrase_gaps(C, A.structure, B.structure)
     best = better(best, (r, pairs, normalized(cost)))
  anchors = beat_pairs(best.pairs, A.beats, B.beats)
  return artifact(version, k, best.r, best.pairs, anchors, scores)
```

Complexity: `O(K_A · K_B)` with `K ≈ 100–300` bars per side: under 10⁵ cells, trivial.

## 7. Diagnostics

`ALN_NONLINEAR_DRIFT` info · `ALN_WEAK` warning · `ALN_LABEL_MAP` info · `ALN_RATIO_AMBIGUOUS` info.

## 8. Benchmarks and tests

Targets: 14 sec 5.5. Tests: ALN-01..08. The synthetic live-variant generator that produces ground truth is in 14 sec 2.4.
