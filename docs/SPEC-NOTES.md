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
