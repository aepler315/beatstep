# 06. Hierarchical musical structure

Crate: `mpe-structure`. Input: `CanonicalAudio`, `BeatArtifact`. Output: `StructureArtifact`.

## 1. The hierarchy

```
Song ─► Section (label A, B, C ...) ─► Phrase (usually 4 or 8 bars) ─► Bar (meter beats) ─► Beat ─► subdivision (½, ¼)
```

Formal definition. Let `B = (b_0 < b_1 < … < b_{N−1})` be the beats and `D = (d_0 < d_1 < … < d_{K−1})` the downbeat indices.

- **Bars.** `bar_k = [d_k, d_{k+1})` in beat indices for `k < K−1`; the last bar ends at `N`. Beats before `d_0` form a pickup bar `bar_{−1}` that is folded into bar 0's section as its anacrusis. `meter_k = d_{k+1} − d_k`.
- **Phrases.** A partition of bars `0..K−1` into contiguous runs `(s_j, ℓ_j)`.
- **Sections.** A partition of phrases into contiguous runs, each with a label `λ ∈ {A, B, …, Z, AA, …}`.

Invariants (STR-01): partitions are exact (every bar in exactly one phrase, every phrase in exactly one section), starts strictly increasing, `ℓ_j ≥ 1`, section `phrases ≥ 1`, labels assigned in order of first appearance (`A` first).

This nesting is the design choice. Structure analysis literature treats boundaries and labels at several levels [lit: nieto2020; paulus2010; mcfee2014]; for a game the tree must be strict, because checkpoints, motifs and zone art hang off it.

## 2. Features at bar resolution

For each bar `k` (beat span → sample span), from the STFT in 05 sec 3:

| Feature | Dimension | Definition |
|---|---|---|
| Chroma | 12 | mean frame chroma over the bar, L2-normalized |
| Timbre | 20 | DCT-II coefficients 1..20 of the mean log-mel frame (MFCC-like), z-scored over the song |
| Rhythm | 8 | onset envelope `O` resampled to 8 equal positions within each beat, averaged over the bar's beats, L2-normalized |
| Energy | 1 | mean RMS dB over the bar, z-scored |

Bar vector `v_k = [w_c·chroma, w_t·timbre/‖·‖, w_r·rhythm, w_e·energy]` with `w_c = 1.0, w_t = 0.8, w_r = 0.6, w_e = 0.4` **[design]**.

Beat-synchronous (here bar-synchronous) features make the matrix tempo-invariant, which is the standard move in structure analysis [lit: muller2015 ch. 4; serra2014].

## 3. Self-similarity and novelty

```
S(i, j) = (cos(v_i, v_j) + 1) / 2                         // K × K, in [0, 1]
```

Additionally compute the **time-lag repetition matrix** `R(i, ℓ) = S(i, i+ℓ)` smoothed along the diagonal with a 4-bar box filter; repeated sections show up as stripes (as in structure features [lit: serra2014]).

Foote novelty [lit: foote2000] with a Gaussian-tapered checkerboard kernel of half-size `h` bars, at two scales `h ∈ {4, 8}`:

```
G_h(a, b) = sign(a)·sign(b) · exp(−(a² + b²) / (2·(h/2)²)),   a, b ∈ [−h, h) \ {0}   (sign(a) = +1 for a ≥ 0 else −1)
N_h(k) = Σ_{a,b} G_h(a, b) · S(k+a, k+b)     (zero outside the matrix)
N(k) = ½·N_4(k)/max N_4 + ½·N_8(k)/max N_8   (multi-scale, in the spirit of [lit: kaiser2013])
```

Add the repetition cue `Q(k)` = number of stripes in `R` that start or end at bar `k` (stripe = run ≥ 4 bars with smoothed `R > 0.8`), normalized to [0, 1]. Boundary evidence: `E(k) = 0.7·N(k) + 0.3·Q(k)`.

## 4. Phrases (original DP)

Phrases are chosen so that (a) phrase starts land on high boundary evidence and (b) lengths are musically regular (4 or 8 bars preferred). Dynamic programming over bars:

```
cost(start s, length ℓ) = −E(s) + π(ℓ)
π(4) = π(8) = 0,  π(2) = 0.6,  π(16) = 0.4,  π(6) = 0.5,  π(ℓ) = 1.0 + 0.1·|ℓ − 4| otherwise,  ℓ ∈ [1, 16]   [design]
Φ(k) = min_{ℓ} ( Φ(k − ℓ) + cost(k − ℓ, ℓ) ),   Φ(0) = 0
```

Backtrace from `Φ(K)`. Ties choose the longer `ℓ`.

## 5. Sections

### 5.1 Boundaries

Candidate boundaries are phrase starts. Choose section boundaries by a second DP over phrases:

```
cost(section from phrase p to q) = −E(start of p) + μ · within_dissimilarity(p..q) + ν
within_dissimilarity = mean over bar pairs in the section of (1 − S)
μ = 1.0, ν = 0.35 (per-section cost discourages over-segmentation)   [design]
minimum 2 phrases per section, except the first and last section (intro/outro may be 1 phrase)
```

### 5.2 Segment similarity and labels

For sections `X` (bars `x_1..x_m`) and `Y` (bars `y_1..y_n`), similarity is the best diagonal path score, which tolerates unequal lengths:

```
σ(X, Y) = max over diagonal offsets δ of  mean_{i} S(x_i, y_{i+δ})   over the overlap, overlap ≥ min(m, n)/2
```

Agglomerative clustering (average linkage) over sections with threshold `θ = 0.78` **[design]**: merge clusters while the best average similarity ≥ θ. Ties merge the pair with the smallest first index. Label clusters `A, B, C, …` by first appearance. `repeat_index` counts occurrences of the label so far (0 for the first).

Key changes in a repeat (a last chorus up a step) should still match: compute chroma similarity as the max over 12 circular shifts **[design]**, the transposition-invariance trick from cover-song work [lit: serra2008].

### 5.3 Function guess (optional, [speculative])

Heuristic only; nothing depends on it except UI text and optional zone art:

- `chorus`: the label with the largest `count × mean intensity` among labels occurring ≥ 2 times.
- `intro`/`outro`: first/last section if it is ≤ 2 phrases and its label occurs once.
- `breakdown`: a section with intensity < 25th percentile and length ≥ 2 phrases.
- otherwise `verse` for the most frequent remaining label, else `null`.

### 5.4 Section intensity and boundary strength

`intensity` = mean of `beat_intensity` over the section's beats (permille). `boundary_strength = quantize_permille(E(first bar), 0, 1)`.

### 5.5 Free play flag

A section whose beats are ≥ 50 % inside `free_regions` gets `free_play: true` (generator does not beat-lock it).

## 6. Edge cases

| Case | Behavior |
|---|---|
| Fewer than 8 bars | One section, one phrase per 4 bars, `info STR_SHORT_SONG` |
| No downbeats | Treat every 4 beats as a bar from beat 0, `warning STR_NO_DOWNBEATS` |
| Meter changes | Bars keep their own meter; phrases count bars |
| Through-composed music (no repeats) | Every section gets a new label; generator still works, motifs just never repeat |

## 7. Pseudocode

```
fn analyze_structure(a, beats) -> StructureArtifact:
  bars = bars_from(beats.downbeats, beats.beats.len())
  V = [bar_vector(a, beats, k) for k in bars]
  S = cosine_ssm(V); R = lag_matrix(S)
  E = 0.7 * norm_multiscale_novelty(S, [4, 8]) + 0.3 * stripe_cue(R)
  phrases = phrase_dp(E)
  sections = section_dp(phrases, E, S)
  labels = cluster(sections, sigma(S, transposition_invariant_chroma=true), theta=0.78)
  return assemble(bars, phrases, sections, labels, intensity, function_guess)
```

Complexity: `O(K²)` for `S` with `K` ≈ 60–200 bars, negligible.

## 8. Structure overrides

Applied after recomputation (05 sec 10): `move_section_boundary {section, bars}` moves the start of section `section` by whole phrases nearest to `bars`; `relabel {section, label}`; `set_free_play {section, value}`. Invariants are re-checked; an op that would break them is skipped with `warning OVR_SKIPPED`.

## 9. Diagnostics

`STR_SHORT_SONG` info · `STR_NO_DOWNBEATS` warning · `STR_NO_REPETITION` info · `OVR_SKIPPED` warning.

## 10. Benchmarks and tests

Targets: 14 sec 5.3. Tests: STR-01..08.
