# 04. Determinism

**Requirement.** The same audio file bytes, the same tileset physics and rules, the same GenParams and the same engine versions MUST produce a bit-identical `Level` (and identical intermediate artifacts) on every supported target:

| Target | Toolchain |
|---|---|
| `x86_64-unknown-linux-gnu` native | stable Rust, release profile |
| `aarch64-apple-darwin` native | stable Rust, release profile |
| `wasm32-unknown-unknown` in Chromium, Firefox, Safari (desktop and mobile) | same crate, `wasm-bindgen` |

Stronger property, used by sharing: **anyone holding an `AnalysisBundle` gets the identical level** regardless of their own audio file, because everything after analysis is integer-only.

## 1. Where nondeterminism comes from, and the rule for each

| Source | Rule |
|---|---|
| Browser audio decoders (`decodeAudioData`) differ by browser and resample to the context rate | Never use them on the canonical path. Decode with Symphonia (pure Rust) inside WebAssembly. Browser decoding is a labeled fallback (05 sec 2.4). |
| Float math libraries (`sin`, `exp`, `log`) differ by platform | Use only `dmath` (sec 2), which wraps the pure-Rust `libm` crate at a pinned version. Never call `f32::sin` etc. from `std` (they lower to platform libm). |
| Fused multiply-add | Forbidden. Never call `mul_add`. Do not enable `-C target-feature=+fma` or relaxed-SIMD. Rust does not contract `a*b+c` on its own. |
| Fast-math, reassociation, auto-parallel reductions | Forbidden. No `-ffast-math`-style flags, no `fadd_fast`, no Rayon `reduce` on floats. |
| SIMD | Allowed only for lane-wise ops whose result per lane equals the scalar op (add, sub, mul, div, sqrt, min/max with no NaN). Horizontal sums MUST use the same fixed tree as the scalar reference. Every SIMD path needs a scalar twin and a determinism test. |
| Denormals | Never flush to zero. Rust on these targets does not set FTZ/DAZ; do not set them. |
| NaN payloads (WebAssembly leaves NaN bits unspecified) | Artifacts never contain NaN. Every function that can produce NaN (division, `ln`, `sqrt`) is guarded; a NaN reaching quantization is a bug and MUST panic in debug and map to 0 with an `error` diag in release. |
| Hash map iteration order | Never iterate a `HashMap` to build output. Use `BTreeMap` or sort keys. |
| Threads | Split work into fixed chunks; merge in chunk index order. |
| Time, locale, environment | Never read the clock, locale, `Math.random` or environment inside a deterministic module. |
| JSON number formatting | Artifacts contain integers only (03). Floats are converted at module boundaries by `quantize()` (sec 3). |

## 2. `dmath`: the numeric layer

All float code in ING, BEAT, STR, FP and ALN uses `f32` (or `f64` where stated) and only these operations:

- IEEE 754 basic ops `+ − × ÷` and `sqrt` (correctly rounded on every target, so identical).
- `dmath::{sin, cos, exp, ln, log10, pow, atan2, floor, round_half_even}` implemented by delegating to `libm` (pure Rust, no platform intrinsics). Pin the exact `libm` version in `Cargo.lock`; upgrading it is a breaking change to every analysis version.
- Comparisons with a total order for sorting: `f32::total_cmp`.

### 2.1 FFT

Use one in-repo radix-2 decimation-in-time complex FFT (scalar), sizes 256..4096, with twiddles generated once from `dmath::sin/cos` in `f64` and rounded to `f32`. Real-input FFTs use the standard half-length packing trick with fixed post-processing order. Third-party FFT crates choose code paths by CPU feature at run time, which breaks cross-target identity; they MAY be used only behind a feature flag on the non-canonical path.

### 2.2 Summation order

Every sum over an array of floats MUST be a left-to-right loop or a documented fixed pairwise tree (`pairwise_sum` with block size 8, then a balanced binary tree over blocks). Each module names which one it uses.

### 2.3 Sorting and ties

Sort with `total_cmp`; ties broken by index ascending. Peak picking: of equal maxima, the earliest frame wins.

### 2.4 Quantization at boundaries

```
quantize_permille(x: f32, lo: f32, hi: f32) -> u16 = clamp(round_half_even((x - lo) / (hi - lo) * 1000), 0, 1000)
quantize_q16(x, lo, hi)                    -> u16 = clamp(round_half_even((x - lo) / (hi - lo) * 65535), 0, 65535)
time_to_sample(frame: i64, offset: f32)    -> i64 = frame·HOP + round_half_even(offset·HOP) + HOP_CENTER
```

### 2.5 Parallel inference

The neural tier (05 sec 7) splits audio into fixed chunks of 1500 frames with 150-frame overlap. Each chunk is computed independently with sequential matmul loops (row-major, inner product left to right). Merging takes, for each frame, the value from the chunk whose center is nearest, earliest chunk on ties. Thread count therefore cannot change output.

## 3. Time

- Analysis times: `i64` samples at 22 050 Hz.
- Physics: `i64` ticks at 240 Hz. Conversions in 03 sec 1, implemented in `reference/detcore.py::sample_to_tick`. Vectors: `vectors/detcore.json` key `sample_to_tick`.
- Wall clock and audio clock appear only in the runtime (13) and the scorer (12), and never feed level generation.

## 4. Randomness

**Generator:** PCG32, XSH-RR output, 64-bit state, seeded exactly like the reference C function `pcg32_srandom_r(initstate, initseq)` [lit: oneill2014]. Reference: `reference/detcore.py::Pcg32`. Check vector: seed `(42, 54)` gives first outputs `2707161783, 2068313097, 3122475824, 2211639955, 3215226955, 3421331566` (`0xa15c02b7 0x7b47f409 ...`, identical to the PCG reference demo's published output).

**Bounded draws:** `below(n)` by rejection with threshold `(2^32 − n) mod n` (same as `pcg32_boundedrand_r`). `weighted(w[])` draws `below(Σw)` and walks the cumulative sum. `shuffle` is Fisher–Yates from the end.

**Seeds:** one stream per purpose, never shared:

```
derive_seed(level_key, domain, index):
  d = SHA-256( "mpe/seed/v1\0" || bytes(level_key hex) || ascii(domain) || 0x00 || u32_be(index) )
  initstate = u64_be(d[0..8]);  initseq = u64_be(d[8..16])
```

Domains used: `gen/plan`, `gen/motif` (index = label index), `gen/geometry` (index = section index), `gen/skin` (index = section), `gen/collectibles`. The first argument is `plan_key` (01 sec 3) for `gen/plan` and `gen/motif`, and `level_key` for the others, so a physics or rules change keeps the musical plan and motif choices and only rebuilds geometry. A module MUST NOT draw from another module's stream. Adding a draw to one domain therefore cannot change another domain's output. GenParams.salt (user "reroll") enters through both keys.

## 5. Canonical JSON and ids

- Serialization for hashing: RFC 8785 (JCS) [lit: rfc8785]. Since artifacts have no floats, JCS reduces to: UTF-8, no whitespace, object keys sorted by UTF-16 code units, integers in plain decimal, strings escaped per JCS. Reference: `reference/detcore.py::jcs`. Vector: `vectors/detcore.json` key `jcs_utf8`.
- Integers MUST stay within ±(2^53 − 1). Anything larger (hash values, 64-bit seeds) is stored as a string or base64.
- `id = "sha256:" + hex(SHA-256(JCS(artifact without its "id" field)))`.
- Binary payloads (fingerprints, features, grids) are base64 strings inside the JSON. Their byte layout is specified with the artifact and is little-endian.

## 6. Decimal parsing for authored numbers

Tileset physics and other human-authored numbers are decimal strings with at most 6 fractional digits, parsed to an exact rational `(num, den)` and converted with integer `round_div` (half away from zero). No binary float touches them. Reference: `detcore.py::parse_decimal`, `round_div`.

## 7. The determinism harness (build in M0)

`mpe-cli determinism-check <corpus-manifest>` runs the whole pipeline on every corpus song and writes one line per artifact: `song_id artifact_kind content_id`. CI runs it on the three native/wasm targets (wasm through Node for CI, plus a scheduled real-browser run with Playwright in Chromium, Firefox and WebKit) and diffs the outputs. Any difference fails the build.

Also run under `cargo miri` for the integer modules (PHY, GEN, SCO) on a small fixture to catch undefined behavior.

## 8. Acceptance tests

DET-01..DET-08 in `15-acceptance-tests.md`. Summary: PCG32 vectors match; JCS vectors match; `sample_to_tick` vectors match; the 50-song determinism corpus is bit-identical across all targets for every artifact; thread count 1 vs 8 gives identical neural activations; a NaN injected before quantization raises the documented diagnostic; `libm` version pinned and checked in CI.
