# 05. Audio ingest and beat analysis

Crates: `mpe-ingest`, `mpe-beat`, `mpe-beat-nn` (optional tier). Outputs: `AudioMeta`, `CanonicalAudio` (in memory only), `BeatArtifact`.

## 1. Goals

1. Turn any common audio file into canonical PCM bit-identically on every target (04).
2. Produce a beat grid good enough that pressing on it feels right: steady where the music is steady, following real tempo changes, and honest about where there is no reliable beat.
3. Two tiers. **Classic** (signal processing, always available, small and fast) and **Neural** (a port of the Beat This model, higher accuracy, optional download). Both deterministic; the artifact records which tier made it.

Why these choices: Ellis's dynamic-programming tracker is simple, well understood and easy to make deterministic [lit: ellis2007]. Neural trackers are clearly more accurate on hard material [lit: bock2016joint; davies2019tcn; foscarin2024]. Beat This releases its code and weights under the MIT license (checked in its README), which allows shipping it. madmom's code is BSD but its models are CC BY-NC-SA 4.0 (non-commercial), so madmom models are excluded. All accuracy figures in this file are **[design]** targets; compare against published numbers by reading the cited papers.

## 2. Ingest

### 2.1 Decoding

- Decoder: Symphonia (pure Rust, MPL-2.0) compiled into `mpe-wasm`. Formats with built-in decoders per its README: WAV, FLAC, MP3, Ogg Vorbis, AAC-LC (MP4/M4A), ALAC. Build a wasm32 spike in M0 to confirm each codec compiles and decodes there **[speculative until the spike passes]**.
- Gapless: where the container gives encoder delay and padding (MP3 LAME/Xing header, MP4 `edts`/`iTunSMPB`), trim them and record `encoder_delay_trimmed`. Where it does not, trim nothing and add `info ING_NO_GAPLESS_INFO`.
- Output `SourcePcm`: native rate, all channels, `f32`, kept in memory for playback (13 sec 2) so that playback and analysis share one timeline.

### 2.2 Downmix

`mono[n] = (Σ_c x_c[n]) / C`, summing channels in index order in `f32`.

### 2.3 Resampling to 22 050 Hz

Rational polyphase resampler with ratio `L/M = 22050/fs` reduced by gcd (44 100 → 1/2, 48 000 → 147/320, 32 000 → 441/640, 96 000 → 147/640).

Kernel (computed in `f64` with `dmath`, then rounded to `f32`, cached per `(L, M)`), defined on the upsampled grid at rate `L·fs`:

```
fc   = 0.92 · 0.5 / max(L, M)                 // cutoff in cycles per upsampled sample [design]
K    = Z · max(L, M),  Z = 16                 // half-length in upsampled samples (16 zero crossings) [design]
h[k] = 2·fc · sinc(2·fc·k) · kaiser(k / K, β = 8.6) · L,     k = −K..K,   sinc(x) = sin(πx)/(πx), sinc(0) = 1
kaiser(x, β) = I0(β·sqrt(1 − x²)) / I0(β),   I0(z) = Σ_{m=0}^{30} ((z/2)^m / m!)²     (fixed 31 terms)
y[j] = Σ_i x[i] · h[j·M − i·L]               // over i with |j·M − i·L| ≤ K, i ascending
```

Sums run in `f32`, `i` ascending; input beyond the ends is zero. The first output sample is aligned to input sample 0 (zero group delay by symmetric kernel).

When `fs == 22050` the resampler is the identity. Output length `= ceil(N_in · L / M)`.

### 2.4 Fallback path

If Symphonia cannot decode the file (for example Opus, HE-AAC), the runtime MAY decode with the browser (`decodeAudioData`) and pass PCM in. The result carries `decode_path: "browser_fallback"` and `warning ING_NONCANONICAL_DECODE`: "This file was decoded by your browser, so the level may differ slightly on other devices. Sharing still works because the share file carries the analysis." The player can always continue.

### 2.5 Limits

| Condition | Severity |
|---|---|
| Decoded duration > 20 min | `warning ING_LONG_FILE` (memory on phones) |
| Decoded duration > 3 h, or > 2^31 canonical samples | `error ING_TOO_LONG` (would exhaust memory) |
| Silent file (peak below −90 dBFS) | `warning ING_SILENT`; analysis returns no beats and the generator makes a free-play level |
| Corrupt stream mid-file | decode what is valid, `warning ING_PARTIAL_DECODE` |

## 3. Front end

Frames are centered: the input is padded with `N/2` zeros at the start, so frame `n` is centered on sample `n·HOP`.

| Quantity | Value |
|---|---|
| STFT | `N = 2048`, `HOP = 256`, periodic Hann window, magnitude `|X|` |
| Mel bank | 80 triangular bands, 30 Hz to 11 000 Hz, HTK mel `m = 2595·log10(1 + f/700)`, peak height 1 |
| Log | `L(n, k) = ln(1 + 1000 · M(n, k))` (log compression as in FMP [lit: muller2015]) |
| Chroma | 12 bins from STFT bins 55 Hz..5 kHz, each bin assigned to its nearest pitch class after tuning correction (sec 8.2), log-compressed, L2-normalized per frame |
| Bass band | mel bands with center < 200 Hz |

## 4. Onset envelope

Spectral flux with a frequency max filter and a lag, after SuperFlux [lit: bock2013superflux]:

```
SF(n) = Σ_k max(0, L(n, k) − max(L(n−μ, k−1), L(n−μ, k), L(n−μ, k+1))),   μ = 2 frames
BF(n) = same sum restricted to bass bands
O(n)  = max(0, SF(n) − mean(SF[n−21 .. n+21]))  /  P99(SF)          // local mean over ±0.25 s
```

Onset peaks: `n` is an onset if `O(n)` is the maximum over `[n−3, n+3]`, `O(n) ≥ mean(O[n−43..n+43]) + 0.05`, and the previous onset is at least 3 frames earlier. Store `[sample, strength]` with `strength = quantize_permille(O(n), 0, 1.5)`, sample refined by parabolic interpolation (sec 6.2).

## 5. Tempo

### 5.1 Tempogram

Autocorrelation of `O` over 8 s windows (689 frames), hop 2 s, lags `τ ∈ [21, 129]` frames (≈ 246 to 40 BPM):

```
A_w(τ) = Σ_n O(n)·O(n+τ) / Σ_n O(n)²     (n over window w, left-to-right sums)
A(τ)   = mean over windows of A_w(τ)
```

### 5.2 Prior and octave handling

```
w(τ) = exp(−½ · (log2(τ / τ0) / σ)²),  τ0 = 43.07 frames (120 BPM),  σ = 0.9   [design; Ellis 2007 also uses a log-Gaussian tempo prior]
S(τ) = w(τ) · (A(τ) + ½·A(2τ) + ½·A(round(τ/2)))       // reward periods whose multiples also repeat [design]
```

Global period `P` = argmax `S` refined by parabolic interpolation (in frames, `f64`), then `P_samples = P·HOP`. Candidates: up to 3 local maxima of `S` with weight `S/ΣS` in permille. `half_double_ambiguity = 1000 · max(S(P/2), S(2P)) / S(P)` clamped to 1000.

### 5.3 Local period

`P_w` per window = argmax of `w(τ)·A_w(τ)` restricted to `|log2(τ/P)| ≤ 0.3`, then median-filtered over 5 windows and linearly interpolated to frames → `P(n)`.

### 5.4 Reporting

`tempo_bpm_milli = round_div(60_000 · SR, round_half_even(P_samples))`. `tempo_cv_permille` = coefficient of variation of inter-beat intervals after tracking, ×1000.

## 6. Classic beat tracker

### 6.1 Variable-period dynamic programming

Ellis's objective [lit: ellis2007] scores a beat sequence `{t_i}` (frames) as

```
C({t_i}) = Σ_i O(t_i) + α · Σ_i F(t_i − t_{i−1}, P),     F(Δ, P) = −(ln(Δ / P))²
```

and maximizes it with the recurrence `C*(t) = O(t) + max_{τ ∈ [t−2P, t−P/2]} (α·F(t−τ, P) + C*(τ))`. Our variation uses the local period `P(t)` from sec 5.3 in place of the constant `P`, so real tempo drift (live recordings, rubato) is followed while each step still prefers the local period. `α = 100` **[design]**. Ties in the max take the latest `τ` (keeps beats as late as possible, then deterministic). Backtrace from the frame with maximal `C*` among the last `P(t_end)` frames. Beats before the first frame where `O` exceeds 0.1 for one second are dropped (silent intros).

### 6.2 Sub-frame refinement

For each tracked frame `t`, find the max of `O` in `[t−2, t+2]`, then parabolic offset `δ = ½·(O(m−1) − O(m+1)) / (O(m−1) − 2O(m) + O(m+1))` clamped to `[−0.5, 0.5]` (0 if the denominator is 0). Raw time `r_i = m·HOP + δ·HOP` samples (`f64`).

### 6.3 Regularization (original)

Games feel better with evenly spaced beats than with beats that follow every small onset wobble. Split the sequence into **stable runs** wherever `|IBI_{i+1}/IBI_i − 1| > 0.08`. In each run solve

```
minimize  Σ_i (b_i − r_i)²  +  λ · Σ_i (b_{i+1} − 2·b_i + b_{i−1})²,      λ = 4 [design]
```

a symmetric positive-definite pentadiagonal system `(I + λ·D₂ᵀD₂) b = r`, solved by banded Cholesky in `f64` in index order. Round each `b_i` half-even to a sample index. Enforce strictly increasing by `b_i = max(b_i, b_{i−1} + 1)`.

### 6.4 Confidence and free regions

```
c_i = quantize_permille( O_peak(i) / median(O over [b_i − P, b_i + P]) , 1, 6 )
```

A **free region** is any run of ≥ 4 consecutive beats with `c_i < 150`, plus any span longer than 4 s without beats. Free regions are stored as sample spans; the generator does not beat-lock actions there (10 sec 4.4).

## 7. Neural tier (Beat This port)

- Model: Beat This `small` checkpoints (≈ 8.1 MB per the README), MIT license for code and weights [lit: foscarin2024]. The front end (sample rate, hop, mel settings) and architecture MUST be replicated exactly from the official repository's inference code; read it there, do not rely on this file for those numbers.
- Inference: a Rust port running on CPU with sequential matmuls and `dmath` activations (04 sec 2.5), chunks of 1500 frames with 150 overlap. Weights downloaded on first use (cached, verified by SHA-256 pinned in the binary).
- Post-processing: Beat This is designed to work without a DBN [lit: foscarin2024]. Peak-pick the beat activation (local max over ±3 frames, value ≥ 0.5 after sigmoid, earliest on ties), refine and regularize exactly as sec 6.2–6.3, confidence `= activation` in permille. Downbeats: peak-pick the downbeat activation the same way, snap each to the nearest beat, then feed the meter DP (sec 8.3) with the downbeat activation as its feature.
- Parity: on the corpus, our port's beat F-measure MUST be within 0.01 of the official PyTorch inference (BEAT-12). Bitwise parity with PyTorch is not required; bitwise identity across our own targets is.
- The UI offers the neural tier as "Better beat detection (downloads 8 MB)". Classic remains the default until BEAT-13 timing targets are met on phones.

## 8. Downbeats and meter (classic tier)

### 8.1 Beat-level features

For beat `i` with span `[b_i, b_{i+1})`:

- `bass_i` = max of `BF` within ±2 frames of the beat.
- `chord_i = 1 − cos(c̄_{i−1}, c̄_i)` where `c̄_i` is the mean chroma over the beat span.
- `loud_i` = mean of `Σ_k L(n,k)` over the beat span.

Each feature is z-scored over the song.

### 8.2 Tuning

Estimate tuning offset (cents, −50..+50) from the circular mean of STFT peak deviations from the 440 Hz equal-tempered grid, weighted by magnitude. Used for chroma here and in version features (07 sec 8).

### 8.3 Meter path DP (original)

States `(M, φ)` with meter `M ∈ {2, 3, 4, 5, 6, 7}` and phase `φ ∈ [0, M)`. Windows of 16 beats, hop 4 beats. Window score

```
E_w(M, φ) = mean_{i ∈ w, (i−φ) mod M = 0} (z_bass_i + z_chord_i + ½·z_loud_i) − mean_{other i ∈ w} (same)
```

Viterbi over windows maximizing `Σ_w E_w(state) + log prior(M) − κ·[state changes]` with prior weights `M=4: 0, 3: −0.3, 2: −0.6, 6: −0.6, 5: −1.0, 7: −1.0` and switch penalty `κ = 2.0` **[design]**. A phase change with the same `M` inserts one irregular bar (pickup, dropped beat). Downbeats are the beats where the decoded state has `(i − φ) mod M = 0`. Meter 2 decodes are reported as bars of 2; structure (06) may merge them.

## 9. Intensity

Per beat: `rms_db_i = 10·log10(mean of x² over the beat span + 1e−10)`, smoothed by a centered moving average over one bar's worth of beats; `dens_i` = number of onsets in the beat span. `raw_i = 0.7·z(rms_db) + 0.3·z(dens)`. `beat_intensity_i` = rank percentile of `raw_i` within the song in permille (ties by index). Rank-based so quiet and loud masters give comparable spreads.

## 10. Analysis overrides

The player can correct the analysis. Ops (schema `override.schema.json`), applied in order to a copy of the BeatArtifact:

| Op | Semantics |
|---|---|
| `tempo_double` | insert `floor((b_i + b_{i+1})/2)` between consecutive beats; new beats copy the left neighbor's confidence and intensity; downbeat indices × 2 |
| `tempo_halve {phase}` | keep beats with `i mod 2 = phase`; each downbeat maps to the nearest kept beat (earlier on ties) |
| `shift_downbeat {beats}` | add `beats` to every downbeat index, drop out-of-range |
| `set_meter {meter, from_bar}` | from that bar on, downbeats every `meter` beats |
| `nudge_all {samples}` | add to every beat and onset, clamp at 0, drop non-increasing |
| structure ops | applied after structure is recomputed from the edited beats (06 sec 8) |

The override id enters the level key. Overrides are never rejected; nonsensical results (zero beats) produce a free-play level with `warning OVR_EMPTY_GRID`.

## 11. Diagnostics

`ING_NO_GAPLESS_INFO` info · `ING_NONCANONICAL_DECODE` warning · `ING_LONG_FILE` warning · `ING_TOO_LONG` error · `ING_SILENT` warning · `ING_PARTIAL_DECODE` warning · `BEAT_LOW_CONFIDENCE` warning (mean confidence < 300) · `BEAT_TEMPO_AMBIGUOUS` info (half_double_ambiguity > 800; UI offers ×2 / ×½) · `BEAT_FREE_REGIONS` info · `BEAT_NN_UNAVAILABLE` info (fell back to classic) · `OVR_EMPTY_GRID` warning.

## 12. Pseudocode

```
fn analyze_beats(a: &CanonicalAudio, p: &BeatParams) -> Result<BeatArtifact>:
  S  = stft(a.pcm, 2048, 256)                 // 04 sec 2.1
  L  = ln1p(1000 * melbank80(|S|))
  O, BF = superflux(L), bassflux(L)
  onsets = pick_onsets(O)
  P, cands, amb = tempo(O)                    // sec 5
  Pn = local_period(O, P)
  if p.tier == Neural and nn_available():
      act_b, act_d = beat_this_small(a)       // sec 7
      raw = peaks(act_b); conf = act_b at raw
  else:
      frames = dp_track(O, Pn, alpha=100)     // sec 6.1
      raw = refine(frames, O); conf = confidence(raw, O, P)
  beats = regularize(raw)                     // sec 6.3
  down = meter_dp(features(beats, BF, chroma(S), L), nn_downbeat_or_none)
  inten = intensity(a.pcm, beats, onsets)
  free = free_regions(beats, conf)
  return BeatArtifact{...}  // quantize everything at the boundary
```

## 13. Benchmarks and tests

Targets: `14-corpus-benchmarks.md` sec 4–5. Tests: ING-01..08, BEAT-01..14 in `15-acceptance-tests.md`.
