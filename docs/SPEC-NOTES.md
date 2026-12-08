# Spec notes: where the build differs from, or fills a gap in, spec 1.0.0

Each entry names the spec section, what the build does, and why.

## M0

1. **`parse_decimal` strictness (04 sec 6, CORE-03).** CORE-03 and `common.schema.json#/$defs/decimal` reject `"8."` and `".5"`, but `spec/reference/detcore.py::parse_decimal` accepts both. The engine follows CORE-03 and the schema. `tools/gen_core_extra.py` records the two lenient cases under `parse_decimal_reference_lenient` so the gap stays visible.
2. **NaN at quantization (04 sec 1 vs DET-06).** Section 1 asks for a panic in debug builds; DET-06 asks for "documented diagnostic, no panic". The engine never panics: NaN maps to 0 and adds an `error` diag `CORE_NAN_QUANTIZED` in every build, so tests and release behave the same.
3. **Determinism harness targets (04 sec 7).** M0 runs x86-64 Linux and wasm32 in Node on every PR. aarch64 macOS runs on pushes to `main`, weekly and on demand, because macOS minutes count 10x against a private repo's free Actions quota. The real-browser Playwright run (Chromium, Firefox, WebKit) is added with the web app in M5, since there is no page to load before then.
4. **Fixture `tileset_default.mptiles` (01 sec 7)** is produced in M4 with the tileset format; the other four fixtures are in `corpus/fixtures`.
5. **Large integers in vectors.** `spec/vectors/detcore.json` stores 64-bit seeds as bare JSON numbers above 2^53. That is fine for a test-vector file (it is never hashed); artifacts that carry 64-bit values still use strings, as 04 sec 5 requires.

## M2

6. **Coyote and buffer boundaries (PHY-09).** The tick order in 09 sec 3 makes these exact: a jump pressed on the tick that is `coyote_ticks` after the walk-off tick still works, one tick later does not; a jump pressed `jump_buffer_ticks` before the first tick that starts on the ground fires on that tick, one tick earlier does not. The tests count ticks that way.
7. **Normalization guard rails (09 sec 2.1).** Besides the listed clamps, negative speeds and accelerations clamp to 0, hitboxes to 1 unit … 64 tiles, coyote and buffer to the schema's 2400 ticks, air jumps to 8, and the jump velocity to 2^24 (with `PHY_CLAMPED`). An unparseable number is `PHY_BAD_NUMBER` (error) because no profile can be made from it; the tileset loader (M4) falls back to the default physics with a warning. The apex search uses the closed form of the reference loop, which gives identical results without the loop's cost for extreme profiles.
8. **Reachability sampling (09 sec 6.2).** Edges are found from every takeoff column (left- and right-aligned), holds 1, 7, 13 … and the full hold, the four policies, and full simulation. This under-approximates the graph, which 09 allows ("every edge the verifier finds is real"). A segment counts as a lethal dead end when walking off either side kills the player.

## M1

9. **Symphonia is vendored (05 sec 2.1, 04 sec 2).** Symphonia's MP3, AAC and Vorbis decoders build their tables with std float functions, which differ by an ulp between platform libms. MP3 and AAC decoded to different PCM on x86-64 and wasm32. `vendor/` holds Symphonia 0.6.1 with those calls routed through the pinned `libm` crate; see `vendor/README.md`. `check_determinism_rules.py` now scans `vendor/` too.
10. **MP4 gapless (05 sec 2.1).** Symphonia's MP4 reader reports no encoder delay. The ingest reads `iTunSMPB`, else the `elst` edit list (what ffmpeg writes), and trims that many frames. ING-02 passes on both.
11. **Truncated files (ING-07).** An MP3 that ends cleanly but short of the frame count its Xing, Info or VBRI tag gives is reported as `ING_PARTIAL_DECODE` (tolerance 2304 frames). Without a tag Symphonia only estimates the length from the bitrate, so a cut CBR file with no tag is not flagged. FLAC and Ogg report the cut from the demuxer. An M4A cut before its `moov` box is `ING_UNSUPPORTED`, since there is nothing to decode.
12. **Length limits are a function (05 sec 2.5).** `mpe_ingest::length_class` holds the 20-minute and 3-hour rules so ING-06 is tested without a 25-minute buffer; an end-to-end test uses 20 min 1 s at 1 kHz.
13. **ING-02 reference.** The test compares against the committed FLAC, which decodes bit-exact to the rendered WAV, because `corpus/gen` is rendered in CI and not committed.
14. **ING-05 without a browser.** The test hands the FLAC's PCM to `ingest_pcm` the way the web app hands over WebAudio's output for Opus. The real browser path is tested with the web app in M5.
15. **ING-08 fuzzing.** `mpe-cli fuzz-ingest` mutates the corpus files (bit flips, boundary values in 32-bit fields, deletes, duplicates, truncation, splices between files) from a PCG32 seed and calls `ingest_bytes` with a 30 s per-case limit and a 3 GiB memory limit. One CPU hour ran locally; CI runs 3 minutes per PR.
16. **Tempo salience (05 sec 5).** `S(τ) = w(τ)·(A(τ) + ½A(2τ))`. The spec's `+½A(τ/2)` term pulled the estimate to the slower octave on most kit tracks.
17. **Local tempo range and transition cost (05 sec 5.3, 6.1).** `LOCAL_RANGE` 0.3 → 0.5 and `ALPHA` 100 → 30, so a 100→130 step and a 90→150 ramp are followed (BEAT-02, BEAT-06).
18. **Music start and end (05 sec 6.1).** The spec's "O above 0.1 for 1 s" start rule fired on fades and count-ins. Music starts (and, our addition, ends) where at least 3 onset peaks (O ≥ 0.25, local maximum over ±3 frames, peaks at least 3 frames apart) fall within 3 s.
19. **Silent runs (05 sec 6.1).** A beat next to a dropped silent run is also dropped when O stays under 0.05 within ±2 frames of it, and each dropped run becomes a free region from the last kept beat to the next. Without this, one stray beat sat in each gap (BEAT-07).
20. **Onset snap (added between 05 sec 6.2 and 6.3).** Each refined beat moves to the sample where 64-sample energy (hop 16, searched from 256 samples before to 1024 after) crosses halfway up a rise of at least 6 dB, plus half a window. Frame-level refinement alone left a median error of about 6 ms; with the snap it is 0.79 ms (BEAT-05).
21. **Octave check (added after 05 sec 6).** After tracking, if onset strength at the midpoints between beats is at least 0.4 of that at the beats, and bass flux at least 0.5, the period is halved and tracking reruns. It needs 8 kept beats and a half period above `TAU_MIN`.
22. **Meter (05 sec 7).** Bass and chord features are read at the frame the beat was tracked on, before the snap. Decoding restarts after any gap longer than 1.5 median beat intervals. A nesting check compares downbeat and half-bar features (Mann–Whitney AUC 0.7): 4 or 6 becomes 2 or 3 when the downbeat is not clearly stronger, and 2 or 3 becomes 4 or 6 when downbeats clearly alternate. The spec's accent feature was dropped; `KAPPA` stays 2.0.
23. **Beat accuracy evaluation.** `tools/eval_beats.py` implements the mir_eval beat F-measure (±70 ms, t ≥ 5 s) in the standard library, so CI needs no installs.
