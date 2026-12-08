# 01. Architecture

## 1. Pipeline

```
 audio file bytes
      │
      ▼
 [INGEST 05]  decode (Symphonia) ─► SourcePcm (native rate, all channels) ──────────────► playback (13)
      │        downmix + resample
      ▼
 CanonicalAudio (mono, 22 050 Hz, f32) ──┬──► [FINGERPRINT 07] ─► FingerprintArtifact
      │                                  │
      ▼                                  │
 [BEATS 05] onset, tempo, beats,          │
            downbeats, intensity          │
      │  BeatArtifact                     │
      ▼                                   │
 [STRUCTURE 06] bars, phrases,            │
                sections, labels          │
      │  StructureArtifact                │
      ├───────────────────────────────────┴──► [ALIGNMENT 08] (two recordings) ─► AlignmentArtifact
      ▼
 ┌─────────────────── AnalysisBundle (integer-only, hashable, shareable) ───────────────────┐
 │ BeatArtifact + StructureArtifact (+ optional AnalysisOverride, AlignmentArtifact)         │
 └──────────────────────────────────────────────────────────────────────────────────────────┘
      │                                tileset package (11) ─► [TILESET 11] validate, normalize
      │                                                          │ PhysicsProfile, TileRules, Skin
      ▼                                                          ▼
 [GENERATOR 10]  plan ─► rhythm groups ─► geometry CSP (uses JumpTable from PHYSICS 09) ─► verify ─► skin
      │  Level (collision grid, golden path, action schedule, checkpoints) + VerifyReport
      ▼
 [RUNTIME 13] game loop on the audio clock ◄─► [SCORING 12] judge inputs ─► ScoreReport + Replay
```

Two properties drive the shape:

1. **Every arrow carries a versioned, integer-only artifact.** Floats exist only inside ingest and analysis. From `BeatArtifact` onward everything is integers, so the generator, physics, verifier and scorer are deterministic in any language without special care (04).
2. **The level depends on the analysis bundle and the physics profile, and on nothing else about the audio file.** A friend with a different encode of the same song gets the identical level by loading the sharer's `AnalysisBundle` and letting fingerprinting (07) confirm the match and measure the offset (13 sec 6).

## 2. Modules and contracts

Every module is a pure function over artifacts. Signatures are written in Rust-like notation; `Result<T>` carries `Diagnostics` (03 sec 7) beside the value, so warnings never stop the pipeline.

| ID | Module | Contract | Spec |
|---|---|---|---|
| CORE | Deterministic core | `dmath`, `Pcg32`, `jcs()`, `content_id()`, `derive_seed()`, fixed time conversions | 04 |
| ING | Ingest | `ingest(bytes: &[u8], hint: FormatHint) -> Result<(SourcePcm, CanonicalAudio)>` | 05 sec 2 |
| BEAT | Beat analysis | `analyze_beats(&CanonicalAudio, &BeatParams) -> Result<BeatArtifact>` | 05 sec 3-8 |
| STR | Structure | `analyze_structure(&CanonicalAudio, &BeatArtifact, &StructParams) -> Result<StructureArtifact>` | 06 |
| FP | Fingerprint | `fingerprint(&CanonicalAudio, &FpParams) -> FingerprintArtifact`; `match_fp(&FingerprintArtifact, &FpIndex) -> MatchResult`; `version_features(&CanonicalAudio, &BeatArtifact) -> VersionFeatures` | 07 |
| ALN | Alignment | `align(&AlignInput, &AlignInput, &AlignParams) -> Result<AlignmentArtifact>` | 08 |
| PHY | Physics | `normalize(&PhysicsSpec) -> Result<PhysicsProfile>`; `step(&mut Body, &PhysicsProfile, &CollisionGrid, Input)`; `jump_table(&PhysicsProfile) -> JumpTable` | 09 |
| GEN | Generator | `generate(&GenInput) -> Result<(Level, VerifyReport)>`; `verify(&Level, &PhysicsProfile) -> VerifyReport` | 10 |
| TS | Tileset | `load_tileset(bytes) -> Result<Tileset>` (never fails except on `error` diagnostics); `tile_rules(&Tileset) -> TileRules` | 11 |
| SCO | Scoring | `judge(&[InputEvent], &Level, &Calibration) -> ScoreReport` | 12 |
| RT | Runtime | game loop, audio clock, renderer, share import/export (TypeScript) | 13 |

Artifacts are listed in `03-shared-types.md` with their schema files.

## 3. Identity and caching

Each artifact has a content id `sha256:<hex>` over its RFC 8785 canonical JSON (04 sec 5). Inputs to a stage are identified by the ids of the artifacts they consume plus the stage's own version string, so every stage is cacheable by key:

```
analysis_key  = content_id({ "audio": sha256(file bytes), "ingest": ING_VERSION, "beat": BEAT_VERSION, "params": BeatParams })
level_key     = content_id({ "beats": id(BeatArtifact), "structure": id(StructureArtifact),
                             "override": id(AnalysisOverride) | null, "physics": id(PhysicsProfile),
                             "rules": id(TileRules), "gen": GEN_VERSION, "params": GenParams })
plan_key      = content_id({ "beats": id(BeatArtifact), "structure": id(StructureArtifact),
                             "override": id(AnalysisOverride) | null, "gen": GEN_VERSION, "params": GenParams })
```

`level_key` is also the root of all generator randomness (04 sec 4). Changing only a tileset's art keeps `physics` and `rules` ids, so the level geometry is unchanged and only the skin differs. Changing physics regenerates geometry from the same musical plan (10 sec 3), so the level still follows the same song structure.

Caches live in the browser's Origin Private File System or IndexedDB, keyed by these ids. No server.

## 4. Versioning

- Each module exposes `VERSION: &str` in semver. Any change that can alter an output bit MUST bump at least the minor version. The version is part of every downstream key.
- Artifacts carry `"schema": "mpe.<artifact>/<major>"`. Readers accept any minor version of their major and ignore unknown fields (forward compatibility); writers emit only known fields.
- Old generator versions SHOULD stay callable (`generate_v1`, `generate_v2`) so shared levels keep regenerating identically. **[design]**

## 5. Repository layout

```
/crates
  mpe-core        types, dmath, Pcg32, jcs, ids, Diagnostics      (04, 03)
  mpe-ingest      Symphonia decode, downmix, resampler             (05 sec 2)
  mpe-beat        onset, tempo, beats, downbeats, intensity        (05)
  mpe-beat-nn     optional neural beat tier (Beat This port)       (05 sec 7)
  mpe-structure                                                    (06)
  mpe-fingerprint                                                  (07)
  mpe-align                                                        (08)
  mpe-physics                                                      (09)
  mpe-gen                                                          (10)
  mpe-tileset     manifest parse, validation, physics normalize    (11)
  mpe-score                                                        (12)
  mpe-wasm        wasm-bindgen facade, worker entry points
  mpe-cli         native CLI: analyze, generate, verify, bench, determinism-check
/web              TypeScript app (Vite), renderer, audio clock, UI (13)
/schemas          copied from this spec; CI validates every artifact against them
/corpus           corpus manifest and synthesis scripts (14)
/bench            benchmark harness and result history
/spec             this folder
```

Each crate depends only on `mpe-core` and the artifact types it consumes. `mpe-gen` MUST NOT depend on `mpe-beat` (only on artifact types), so the generator can be built and tested from fixtures before analysis exists.

## 6. Threads and workers (web)

- The UI thread never runs analysis. `mpe-wasm` runs in a dedicated Web Worker; a second worker MAY run fingerprinting in parallel.
- Parallel work inside a stage (for example neural inference over chunks) MUST merge results in a fixed order (04 sec 2.5) so the output is independent of scheduling.
- Progress is reported per stage with an integer permille so the UI can show a bar.

## 7. Build order (milestones)

Modules with fixtures can be built in parallel; the critical path is CORE → ING → BEAT → STR → GEN integration.

| Milestone | Content | Parallel tracks | Exit criteria |
|---|---|---|---|
| M0 | `mpe-core`, schemas in CI, determinism harness running on 4 targets | | 15: CORE-*, DET-01..03 |
| M1 | Ingest + classic beat tracker | PHY (M2), TS parser (M4) | ING-*, BEAT-01..10 |
| M2 | Physics, jump tables, reachability | | PHY-* |
| M3 | Generator on fixture analyses | needs M2 | GEN-* |
| M4 | Tileset format, default tileset, validation | | TS-* |
| M5 | Runtime, audio clock, scoring, calibration | needs M1-M4 | RT-*, SCO-* |
| M6 | Structure analysis wired into generator | | STR-* |
| M7 | Fingerprint + level share files | | FP-*, SHARE-* |
| M8 | Alignment (encode-to-encode, then live-to-studio) | needs M6, M7 | ALN-* |
| M9 | Neural beat tier | optional | BEAT-11..14 |

Fixtures for parallel work (all in `/corpus/fixtures`, produced in M0 by hand or by the synthesis scripts in 14 sec 2): `beats_click_120.json`, `beats_ramp_90_150.json`, `structure_ABABCB.json`, `physics_default.json` (= `vectors/physics.json` profile), `tileset_default.mptiles`.
