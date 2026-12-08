# Working in this repo

- `spec/` is the source of truth (spec set 1.0.0). Read `spec/01`–`04` before touching a module. Deviations go in `docs/SPEC-NOTES.md`.
- Determinism rules (spec 04) are enforced: no `mul_add`, no std float transcendentals outside `mpe_core::dmath`, no `HashMap` iteration into outputs, `libm` pinned. `python3 -I tools/check_determinism_rules.py` checks the static part.
- Artifacts are integer-only JSON; ids are `mpe_core::content_id`. Validate artifacts with `python3 -I tools/validate_schemas.py <paths>`.
- Run before pushing: `cargo test --workspace --release`, `cargo run -p mpe-cli -- vectors spec/vectors`, and the wasm determinism diff (see `.github/workflows/ci.yml`).
- Warn, don't block: only things that would crash, hang or exhaust memory are `error`; everything else is a dismissable `warning`.
