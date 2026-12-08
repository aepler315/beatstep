# 15. Acceptance tests

Every test has an ID, what it checks, and what passes. "Corpus" tiers are in 14 sec 2. A module is done when all of its tests pass in CI; tests that need the public annotation sets (14 sec 2.6) report but do not gate. Each test file in the repo names the IDs it covers.

Conventions: "vector" means a value in `vectors/*.json`, produced by `reference/make_vectors.py`. "Schema-valid" means valid against `schemas/` with Draft 2020-12.

## CORE (deterministic core, M0)

| ID | Check | Pass |
|---|---|---|
| CORE-01 | Every schema in `schemas/` passes `check_schema`; every artifact the pipeline writes is schema-valid | all valid |
| CORE-02 | `round_div` half away from zero on ±, all sign combinations of a table of 40 cases | matches `detcore.py` |
| CORE-03 | `parse_decimal` accepts `"8"`, `"8.0"`, `"0.000001"`, `"-3.5"`; rejects `"1e3"`, `"8."`, `".5"`, 7 fractional digits, empty | as listed |
| CORE-04 | `content_id` ignores the `id` field and key order; changes when any value changes | property test, 10 000 cases |
| CORE-05 | Grid RLE round-trip for random grids up to 4096 × 2000; decoder rejects a wrong cell count with `error` | round-trip exact; rejection |
| CORE-06 | Time conversions: `sample_to_tick`, `tick_to_sample`, `sample_to_us`, `bpm_milli` on vectors and on random inputs against exact rational arithmetic | exact |

## DET (determinism, 04)

| ID | Check | Pass |
|---|---|---|
| DET-01 | PCG32 vectors: seed (42, 54) first six outputs; `below(10)`, `weighted`, `shuffle` sequences | equal to vector |
| DET-02 | JCS vector `jcs_utf8`; floats rejected | equal; error on float |
| DET-03 | `sample_to_tick` vectors (22050 → 240, 1102500 → 12000) and `derive_seed` vector | equal |
| DET-04 | `determinism-check` on the 50-item corpus (14 sec 2.7) on native x86-64, native aarch64, wasm32 in Node and in Chromium, Firefox and WebKit | every artifact id identical |
| DET-05 | Neural tier with 1 thread vs 8 threads (where threads exist) | identical activations and BeatArtifact |
| DET-06 | A NaN injected before quantization in analysis | documented diagnostic, no panic, deterministic output |
| DET-07 | `libm` and `dmath` versions pinned; CI fails if `Cargo.lock` changes them without a version bump of `ING_VERSION`/`BEAT_VERSION` | enforced |
| DET-08 | Build flags: no FMA contraction, no fast-math; `cargo miri test` on PHY, GEN, SCO fixtures | flags checked by a build script; miri clean |

## ING (ingest, 05 sec 2)

| ID | Check | Pass |
|---|---|---|
| ING-01 | Decode WAV, FLAC, MP3, Ogg Vorbis, AAC-LC, ALAC versions of one tier-2.1 track, native and wasm32 | all decode; canonical PCM identical across targets per file |
| ING-02 | Gapless: MP3 with LAME header and M4A with `iTunSMPB` | encoder delay trimmed; first beat within 1 ms of the WAV source |
| ING-03 | Downmix order | equals reference sum in channel order |
| ING-04 | Resampler from 44.1, 48, 32, 96 kHz: length `ceil(N·L/M)`; sine at 1 kHz keeps amplitude within 0.1 dB; 13 kHz tone (above the 11 025 Hz output Nyquist, past the transition band) attenuated ≥ 60 dB | as stated |
| ING-05 | Opus file goes through the browser fallback | `decode_path: browser_fallback`, `ING_NONCANONICAL_DECODE` warning, level still generated |
| ING-06 | Limits: 25-minute file → `ING_LONG_FILE`; silent file → `ING_SILENT` and a free-play level | as stated |
| ING-07 | Truncated MP3 | `ING_PARTIAL_DECODE`, no panic |
| ING-08 | Fuzz the decoder entry point for 1 CPU hour | no panic, hang or memory blow-up |

## BEAT (beats, tempo, meter, 05)

| ID | Check | Pass |
|---|---|---|
| BEAT-01 | Tier 2.1 constant tempo 60–200 BPM | beat F ≥ 0.98 |
| BEAT-02 | Tier 2.1 ramps and steps | beat F ≥ 0.95 |
| BEAT-03 | Tier 2.1 rubato ±5 % and swing | beat F ≥ 0.95 |
| BEAT-04 | Tempo octave: 70 and 140 BPM versions of one pattern | reported tempo within 4 % of truth; `BEAT_TEMPO_AMBIGUOUS` only when the prior is near the boundary |
| BEAT-05 | Sub-frame refinement | median beat error ≤ 3 ms on tier 2.1 |
| BEAT-06 | Regularization keeps true tempo changes (step 100 → 130 BPM) | no beat more than 20 ms off near the step |
| BEAT-07 | Free regions on tier 2.1 gaps | span-overlap F ≥ 0.9; no beats invented inside silent gaps |
| BEAT-08 | Downbeats and meter on tier 2.1, all meters | downbeat F ≥ 0.9; meter correct on ≥ 90 % of tracks |
| BEAT-09 | Overrides: each op in 05 sec 10 on a fixture | expected BeatArtifact; `OVR_EMPTY_GRID` case yields a free-play level |
| BEAT-10 | Real music (Harmonix, reporting) | beat F ≥ 0.75, downbeat F ≥ 0.55 (report) |
| BEAT-11 | Neural model download, hash check, and fallback when unavailable | weights verified by SHA-256; `BEAT_NN_UNAVAILABLE` on failure, classic result used |
| BEAT-12 | Neural port vs official Beat This inference on 100 tier-2.3 and Harmonix tracks | beat F within 0.01 |
| BEAT-13 | Neural tier timing on the reference phones | ≤ 60 s for a 4-minute song; otherwise stays opt-in |
| BEAT-14 | Neural tier on Harmonix (reporting) | beat F ≥ 0.85, downbeat F ≥ 0.75 (report) |

## STR (structure, 06)

| ID | Check | Pass |
|---|---|---|
| STR-01 | Invariants of 06 sec 1 on every corpus item | always hold |
| STR-02 | Bars from downbeats on tier 2.2 | exact |
| STR-03 | Phrase boundaries on tier 2.2 | F ≥ 0.95 |
| STR-04 | Section boundaries on tier 2.2 | F at 0.5 s ≥ 0.95 |
| STR-05 | Labels on tier 2.2, including songs with a last-chorus key change | pairwise F ≥ 0.90; transposed chorus gets the chorus label |
| STR-06 | Edge cases of 06 sec 6 | behaviors and diagnostics as listed |
| STR-07 | Structure overrides; an invalid op | applied; invalid op skipped with `OVR_SKIPPED` |
| STR-08 | Harmonix and SALAMI (reporting) | section boundary F at 3 s ≥ 0.50 (report) |

## FP (fingerprint, 07)

| ID | Check | Pass |
|---|---|---|
| FP-01 | Hash packing and landmark extraction on a fixture | equal to the golden file; identical across targets |
| FP-02 | Excerpt windows at 15/50/80 %; `onset_excerpt` frame bounds twice the fingerprint bounds | exact |
| FP-03 | Identification of 10 s and 5 s queries from tier-2.5 encodes against an index of the tier-2.3 set | ≥ 99 % and ≥ 95 % |
| FP-04 | Queries from 500 songs absent from the index | false positives ≤ 0.1 % |
| FP-05 | Offset after refinement on re-encodes with known offsets | median ≤ 2 ms, 95th percentile ≤ 5 ms |
| FP-06 | Speed changes ±0.05 %, ±0.5 %, ±2 % | speed error ≤ 100 ppm |
| FP-07 | Version identification: studio vs synthetic live variants (positive) and other songs (negative), threshold 0.25 | precision ≥ 0.95, recall ≥ 0.85 [design] |
| FP-08 | Query shorter than 5 s | `FP_TOO_SHORT` warning, no panic |
| FP-09 | Match time against one share excerpt | ≤ 50 ms desktop |

## ALN (alignment, 08)

| ID | Check | Pass |
|---|---|---|
| ALN-01 | Recording alignment on tier 2.5 | time-map error 95th percentile ≤ 5 ms |
| ALN-02 | Nonlinear drift (a 0.1 % speed wobble added) | `ALN_NONLINEAR_DRIFT`; error ≤ 10 ms |
| ALN-03 | Version alignment bar accuracy on tier 2.4 | ≥ 90 % |
| ALN-04 | Inserted solo section | aligned as a gap (live-only bars) |
| ALN-05 | Repeated last chorus | both live choruses map to the studio chorus or the repeat is a gap, matching ground truth |
| ALN-06 | Half and double tempo live version | correct beat ratio chosen |
| ALN-07 | Label map on tier 2.4 | ≥ 95 % correct |
| ALN-08 | Unrelated songs | `ALN_WEAK`; artifact still emitted |

## PHY (physics, 09)

| ID | Check | Pass |
|---|---|---|
| PHY-01 | `normalize(default_spec)` | equals `default_profile` vector |
| PHY-02 | `full_hold_ticks`, apex at full hold and tap | 92, 229411, 78151 |
| PHY-03 | Landing ticks at the same height | 167 full hold, 74 tap |
| PHY-04 | `solve_beat_jump` vectors (120, 150 BPM, one and two beats; 90 BPM two beats) | equal to vectors |
| PHY-05 | Golden trace on the vector level | final row and `trace_sha256` equal |
| PHY-06 | Takeoff window on the vector level at hold 92 | `[490, 566, 77]` |
| PHY-07 | No tunneling: velocities up to the clamp against 1-tile walls and floors, 10 000 random cases | never passes through a solid cell |
| PHY-08 | One-way tiles: land from above, pass from below and sideways | as stated |
| PHY-09 | Coyote and buffer at their boundaries (exactly `coyote_ticks` after walking off; press `jump_buffer_ticks` before landing) | jump happens; one tick beyond does not |
| PHY-10 | Rust implementation vs `physics_ref.py` on 1 000 random profiles and input scripts | identical traces |

## GEN (generator, 10)

| ID | Check | Pass |
|---|---|---|
| GEN-01 | Same inputs twice, and on every target | identical Level bytes |
| GEN-02 | Changing only tileset art | identical Level |
| GEN-03 | Changing physics | same plan (action ticks, verbs) and new geometry |
| GEN-04 | Every action tick is a grid tick of its section; spacing ≥ `Δmin` | always |
| GEN-05 | Verification over the 10 000-generation sweep (14 sec 5.7) | 100 % pass; no `GEN_UNVERIFIED` |
| GEN-06 | Softlock check over the same sweep | 0 softlocks |
| GEN-07 | Motif agreement on repeated labels | ≥ 75 % of slots |
| GEN-08 | Windows stored on actions match the difficulty row and the 10 sec 6.2 cuts | exact |
| GEN-09 | Free-play sections and free regions | no judged actions inside; zones flagged |
| GEN-10 | Live-version transfer on tier 2.4 pairs | transferred share ≥ 80 % of aligned bars; `GEN_TRANSFER_RATE` reported |
| GEN-11 | Fallback: a section made impossible by an extreme tile rule | `GEN_FALLBACK`; level still verified |
| GEN-12 | Timing on a 10-minute song at d5 | within 14 sec 5.1 |

## TS (tilesets, 11)

| ID | Check | Pass |
|---|---|---|
| TS-01 | Minimal example manifest (11 sec 3.1) loads | no errors or warnings |
| TS-02 | `physics_id` equal for `"8"` vs `"8.0"`; `rules_id` changes with a generation rule | as stated |
| TS-03 | Each resource cap in 11 sec 8.1, just under and just over | under loads; over gives `error`, no crash |
| TS-04 | Zip bomb (ratio 1000 : 1), path traversal names, nested ZIP | rejected with `error`; nothing written to disk |
| TS-05 | Malformed optional fields, missing roles, out-of-bounds rects, unknown fields | loads with the listed warnings or info |
| TS-06 | `bitmask4` and `blob47` masks on a fixture grid | expected variant keys; 47 distinct blob masks |
| TS-07 | Zone selection by label and intensity, tie order | expected zones |
| TS-08 | Decor WFC with a `decor_example`; contradiction case | deterministic decor; `SKIN_FALLBACK` after 4 attempts |
| TS-09 | PNG fuzzing through the loader for 1 CPU hour | no panic, hang or memory blow-up |
| TS-10 | Import by URL with a hash from an index; tampered file | cached by hash; tampered file rejected with a warning and not used |

## SCO (scoring, 12)

| ID | Check | Pass |
|---|---|---|
| SCO-01 | Grade boundaries at 35, 70, 120 ms, both signs | exact grades |
| SCO-02 | Judging against the nearest grid time: press one beat late on the next beat | perfect |
| SCO-03 | Attribution by place after a respawn and after stopping | presses go to the right actions |
| SCO-04 | Score from a replay on every target | identical ScoreReport |
| SCO-05 | Combo multiplier and pace bonus on a scripted replay | equal to a hand-computed value |
| SCO-06 | Drops and free-play actions | not judged |
| SCO-07 | Golden-path replay | all perfect, grade S |
| SCO-08 | Tap test with synthetic taps offset by +40 ms ± 10 ms jitter and outliers | `audio_offset_us` within 5 ms of 40 000 |
| SCO-09 | Assist flags | `assist: true` in the report; level unchanged |
| SCO-10 | Replay size for 600 events | < 5 KB |

## RT (runtime, 13)

| ID | Check | Pass |
|---|---|---|
| RT-01 | Simulation tick tracks song time over a 10-minute play at 60 Hz and 120 Hz displays | drift 0 ticks |
| RT-02 | Rollback: events delivered 10–200 ms late | identical trace to on-time delivery |
| RT-03 | Chunked playback seams | no gap or click; sample-exact continuity |
| RT-04 | Pause and resume | song time continuous; no tick skipped |
| RT-05 | Respawn: audio seeks one bar before the checkpoint; control returns at the checkpoint tick | as stated; player on the golden path when holding right |
| RT-06 | Stalled tab (2 s block) | resync without desync; audio resumes in step |
| RT-07 | End policy `loop_last_phrase` | seamless loop until the goal |
| RT-08 | Frame CPU on reference devices | within 14 sec 5.1 |

## SHARE (sharing, 13 sec 6)

| ID | Check | Pass |
|---|---|---|
| SHARE-01 | Export, then import with the same file | identical `level_key`; offset 0 |
| SHARE-02 | Import with a different encode (tier 2.5) | identical `level_key`; offset within 5 ms of truth |
| SHARE-03 | Import with a speed-changed copy (±2 %) | `SHARE_SPEED_MISMATCH`; plays with the linear map |
| SHARE-04 | Import with the wrong song | `SHARE_NO_MATCH`; both options offered; no block |
| SHARE-05 | Share from an older `gen_version` | `SHARE_KEY_MISMATCH` warning; level plays |
| SHARE-06 | Share contains no audio; size for a 4-minute song | no PCM or compressed audio in the file; ≤ 250 KB |
