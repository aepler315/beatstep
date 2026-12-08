# 14. Corpus, metrics and benchmarks

The corpus gives every module exact ground truth where possible (synthetic audio), real-world robustness where needed (Creative Commons music and public annotation sets), and private material only by choice. Every number marked **[design]** is a target chosen for this project, to be revisited after the first measurements; none is a published result.

## 1. Rules

- Nothing whose license forbids redistribution is committed. Public datasets whose audio is not freely redistributable are used through their own download instructions, with annotations and a hash list in the repo.
- Every corpus item has a manifest entry: `id`, `source`, `license`, `sha256` of the audio, ground-truth file, tags.
- Synthetic items are regenerated from seeds by `/corpus/scripts`, so only the scripts and seeds are committed.
- Encoders such as FFmpeg and LAME are developer tools for building corpus variants. They are never shipped.

## 2. Corpus tiers

### 2.1 Synthetic pulse tracks (exact beats)

Rendered by `corpus/scripts/pulse.py` from a seed:

- Tempo: constant 60–200 BPM; linear ramps (e.g. 90→150 BPM); steps; sinusoidal rubato ±5 %; swing 55–67 %.
- Meter: 2/4, 3/4, 4/4, 5/4, 6/8, 7/8, with accented downbeats at varied strengths.
- Content: click, kick-snare-hat pattern, or plucked bass; optional noise floor at −40 to −20 dB.
- Gaps: silent or beatless pad spans of 2–10 s (expected `free_regions`); 0–3 s silent lead-in.
- Ground truth: beat and downbeat sample times, meter, free regions.

Fixtures `beats_click_120.json` and `beats_ramp_90_150.json` (01 sec 7) come from this tier.

### 2.2 Synthesized structured songs (exact structure)

`corpus/scripts/song.py` builds a song from a form string (`ABABCB`, `AABA`, `IVCVCBCCO`, …): each label gets its own drum pattern, bass line, chord progression and lead motif drawn from the seed; sections are 4, 8 or 16 bars, phrases 4 or 8 bars with occasional 2- or 6-bar extensions; an optional last-chorus key change of +1 or +2 semitones tests transposition invariance. Rendering uses a small deterministic synthesizer (oscillators, noise drums, simple envelopes). Ground truth: beats, downbeats, bars, phrases, sections, labels.

200 songs; fixture `structure_ABABCB.json` comes from this tier.

### 2.3 Real music under Creative Commons

A subset of the Free Music Archive dataset [lit: defferrard2017], restricted to tracks whose per-track license allows redistribution of copies for testing (CC0, CC BY, CC BY-SA), listed by track id and hash and fetched by script. No beat annotations exist for these tracks, so they serve robustness (no crashes, determinism, performance across genres and production styles) and fingerprint tests, where the ground truth comes from our own re-encodes.

### 2.4 Synthetic live variants (exact alignment)

`corpus/scripts/live_variant.py` turns a tier-2.2 song into a "live version" by applying a recorded edit list:

| Change | Range |
|---|---|
| Global tempo factor | 0.90–1.10 |
| Tempo drift | random walk, ±3 % over the song |
| Per-beat timing jitter | σ = 10 ms |
| Structural edits | repeat a phrase, drop a phrase, insert a 4–8-bar new section (solo), repeat the last chorus, extend the outro |
| Transposition | 0, ±1, ±2 semitones |
| Timbre | swap synthesizer patches, change drum kit |
| Room | convolution with a synthetic decaying-noise impulse response (RT60 0.8–2.5 s) |
| Crowd | crowd-noise bed −30 to −15 dB, applause before and after |

The edit list gives exact ground truth: the bar correspondence (or gap) for every live bar, and the label map. 300 pairs.

### 2.5 Encodes and edits (exact offsets)

Every tier-2.1–2.3 item is also produced as: MP3 128 kbit/s CBR, MP3 VBR V5, AAC-LC 128 kbit/s, Ogg Vorbis q3, Opus 96 kbit/s, FLAC; at 44.1 and 48 kHz; with 0–2 s of silence added or 0–1 s trimmed at the start; gain ±6 dB; and speed changes of ±0.05 %, ±0.5 % and ±2 % (resampling, so pitch moves too). Ground truth: the exact offset and speed of each variant relative to its source.

### 2.6 Public annotation sets (evaluation only)

| Set | Annotations | Use |
|---|---|---|
| Harmonix Set [lit: nieto2019harmonix] | beats, downbeats, functional sections for pop songs | beat, downbeat and structure accuracy |
| SALAMI [lit: smith2011salami] | expert structural annotations at two levels; part of its audio comes from the Internet Archive's Live Music Archive | structure accuracy, live recordings |
| Ballroom [lit: gouyon2006] | tempo (beat annotations were added later by other authors) | tempo accuracy |

Developers obtain the audio as each set's maintainers describe. Results on these sets are reported in CI only on machines that have them; the release gates use tiers 2.1–2.5, which every machine can build.

### 2.7 Determinism corpus

50 items: 30 synthetic (tiers 2.1, 2.2, 2.4) and 20 from tier 2.3, each in two encodes. Used by `determinism-check` (04 sec 7).

### 2.8 Ashton's own songs

Optional and private. Never committed; the harness accepts a local manifest path.

## 3. Metrics

Beat and segment metrics are computed with `mir_eval` [lit: raffel2014] in a developer-only Python harness, so our definitions match the field's.

| Area | Metric |
|---|---|
| Beats | F-measure with ±70 ms tolerance; CMLt and AMLt continuity measures [lit: davies2009tr]; information gain [lit: davies2011] |
| Downbeats | F-measure ±70 ms |
| Tempo | Accuracy 1 (±4 %), Accuracy 2 (±4 % allowing factors 2, 3, ½, ⅓) [lit: gouyon2006] |
| Bars and phrases (synthetic) | boundary F-measure, exact bar index match |
| Sections | boundary hit rate F at 0.5 s and 3 s; pairwise frame-clustering F and normalized conditional entropy for labels |
| Fingerprint | identification rate (correct and accepted), false-positive rate on songs absent from the index, offset error (median and 95th percentile, ms), speed error (ppm) |
| Alignment | bar accuracy (share of live bars mapped to the ground-truth studio bar, gaps included); label-map accuracy; time-map error for recording alignment (ms) |
| Generator | verification pass rate, fallback rate (sections), softlocks, motif agreement on repeats (share of identical verb and height-class slots), share of takeoffs on grid ticks |
| Determinism | share of artifacts identical across targets |

## 4. Benchmark method

- Reference input: a 4-minute 44.1 kHz stereo MP3 at 192 kbit/s, plus the tier-2.7 corpus for spread.
- Reference desktop **[design]**: a 4-core laptop CPU from about 2020, Chromium-based browser.
- Reference phones **[design]**: one mid-range Android phone from about 2021 and one iPhone from about 2020, current browsers.
- Rust micro-benchmarks with `criterion`; WASM benchmarks in headless Chromium via Playwright on CI; phones measured by hand before each release using the in-app benchmark page (`/bench`), which reports per-stage times.
- Report the median of 5 runs after one warm-up run.

## 5. Targets

### 5.1 Timing [design]

| Stage | Desktop | Phone |
|---|---|---|
| Decode (05 sec 2) | ≤ 1.5 s | ≤ 4 s |
| Classic beat analysis (05) | ≤ 2 s | ≤ 6 s |
| Neural tier (05 sec 7) | ≤ 15 s | ≤ 60 s |
| Structure (06) | ≤ 0.3 s | ≤ 1 s |
| Fingerprint (07) | ≤ 0.5 s | ≤ 1.5 s |
| Fingerprint match against a share | ≤ 50 ms | ≤ 150 ms |
| Version alignment (08) | ≤ 0.5 s | ≤ 1.5 s |
| Generation (10 sec 5) | ≤ 0.5 s | ≤ 2 s |
| Verification (10 sec 8) | ≤ 1 s | ≤ 3 s |
| Frame CPU at 60 fps, simulation plus render submit | ≤ 4 ms | ≤ 8 ms |
| Peak memory, whole app during analysis | ≤ 500 MB | ≤ 300 MB |

### 5.2 Beats and tempo [design]

| Measure | Classic | Neural |
|---|---|---|
| Beat F on tier 2.1 | ≥ 0.98 | ≥ 0.98 |
| Beat F on Harmonix | ≥ 0.75 | ≥ 0.85 |
| Downbeat F on Harmonix | ≥ 0.55 | ≥ 0.75 |
| Tempo Accuracy 2 on Ballroom | ≥ 0.90 | ≥ 0.90 |
| Free regions on tier 2.1 (span overlap F) | ≥ 0.9 | ≥ 0.9 |
| Neural port vs official inference (BEAT-12) | | within 0.01 F |

The Harmonix figures are first guesses for this project's implementation. Published systems report a range of scores under different protocols, so the neural row is checked against our own run of the official Beat This inference.

### 5.3 Structure [design]

- Tier 2.2: bar and phrase boundaries F ≥ 0.95; section boundaries F at 0.5 s ≥ 0.95; label pairwise F ≥ 0.90; labels after a key change still match (STR-05).
- Harmonix and SALAMI: section boundaries F at 3 s ≥ 0.50 **[speculative: unsupervised methods vary widely across these sets; adjust after measurement]**.

### 5.4 Fingerprint [design]

- Identification of 10 s queries from tier-2.5 encodes: ≥ 99 %; 5 s queries: ≥ 95 %.
- False positives on absent songs: ≤ 0.1 % of queries.
- Offset error after refinement: median ≤ 2 ms, 95th percentile ≤ 5 ms.
- Speed error: ≤ 100 ppm for speed changes up to ±2 %.

### 5.5 Alignment [design]

- Version alignment, tier 2.4: bar accuracy ≥ 90 %; label-map accuracy ≥ 95 %.
- Recording alignment, tier 2.5: time-map error 95th percentile ≤ 5 ms.

### 5.6 Physics [design]

≥ 20 million ticks per second native, ≥ 5 million in WebAssembly (09 sec 7).

### 5.7 Generation [design]

- 100 % of levels verified (G2–G4) over 10 000 generations: every fixture and tier-2.2 song × difficulties 1–5 × salts 0..N.
- 0 softlocks over the same set.
- Section fallback rate ≤ 2 %.
- Motif agreement on repeated labels ≥ 75 % of slots.
- Generation and verification within the 5.1 timing on a 10-minute song at d5.

### 5.8 Determinism

100 % of artifacts identical across all targets (DET-04). No tolerance.

## 6. Human playtests [speculative]

Automated checks prove that levels are playable; they cannot prove that levels feel musical. Before calling the generator done, run small playtests: 5–10 players, 6 songs across genres and tempos, d2 and d4, recording replays. Ask per level: did jumps feel on the music (1–5), was it fair (1–5), did the repeat of a chorus feel familiar. Use the replays to measure timing error distributions and death locations. These results tune the difficulty table (10 sec 3.1) and the judgment windows (12 sec 3).
