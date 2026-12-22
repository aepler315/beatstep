# Vendored Symphonia 0.6.1

These five crates are Symphonia 0.6.1 from crates.io with one kind of change: every call to a
std float function (`sin`, `cos`, `tan`, `atan`, `exp`, `powf`, `powi`) goes through
`symphonia-core/src/detmath.rs`, which calls the pure-Rust `libm` crate pinned for the engine.

| Crate | Why it is here |
|---|---|
| symphonia-core | adds `detmath` (the `DetFloat` trait) |
| symphonia-bundle-mp3 | IMDCT, window and requantization tables |
| symphonia-codec-aac | IMDCT, window and dequantization tables |
| symphonia-codec-vorbis | window and floor tables |
| symphonia-format-ogg | depends on the patched core |

**Why.** std hands these functions to the platform's libm. glibc, Apple's libm and the wasm32
libm can disagree by one ulp, and that was enough for MP3 and AAC to decode to different PCM
on x86-64 Linux and in wasm32 (found in M1). With the tables built from `libm`, the
determinism check in CI gives identical output for every format on every target.

Each vendored `Cargo.toml` also allows the `dead_code` lint, because one upstream field is
unused once the crates build inside this workspace.

**License.** Symphonia is MPL-2.0. Each crate keeps its upstream `LICENSE` file, and every
modified source file is covered by MPL-2.0. The rest of this repository is MIT and is not
affected, because MPL-2.0 applies file by file. Anyone shipping a build must make the source of
these files available, which this directory does.

**Re-vendoring** (for example to move to a newer Symphonia):

1. Change the version in `tools/vendor_symphonia.py` and in `crates/mpe-ingest/Cargo.toml`.
2. Run `cargo fetch` so the registry holds the new crates.
3. Run `python3 tools/vendor_symphonia.py`. It deletes and recopies each crate directory, then
   applies the edits. This README is not touched.
4. Run `python3 tools/check_determinism_rules.py`, `cargo test --workspace --release` and the
   determinism check on native and wasm. If an upstream file calls a float function the script
   does not list, the rules check fails and names the file.
