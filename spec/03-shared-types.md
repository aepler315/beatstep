# 03. Shared types

Every artifact below has a JSON Schema in `schemas/`. The schemas are normative for field names and ranges; this file explains meaning and units. Artifacts that are hashed (01 sec 3) MUST contain only integers, strings, booleans, null, arrays and objects. **No floats anywhere in an artifact.**

## 1. Units and constants

| Name | Value | Meaning |
|---|---|---|
| `SR` | 22 050 | Canonical sample rate (Hz). All analysis times are sample indices at this rate. |
| `HOP` | 256 | Analysis hop (samples); frame rate `SR/HOP` = 86.13 fps. |
| `TICK_HZ` | 240 | Physics ticks per second. |
| `U` | 65 536 | Units per tile. Positions are `i64` units, velocities `i32` units/tick. |
| `PERMILLE` | 0..1000 | Fractions and confidences. |
| `Q16` | 0..65 535 | Dense quantized values (activations, features). |

Time conversions (normative, integer, from `reference/detcore.py`):

```
sample_to_tick(s)  = floor((2·s·TICK_HZ + SR) / (2·SR))        // nearest tick, half up
tick_to_sample(t)  = floor((2·t·SR + TICK_HZ) / (2·TICK_HZ))
sample_to_us(s)    = floor((2·s·1_000_000 + SR) / (2·SR))
bpm_milli(period_samples) = round_div(60_000·SR, period_samples)   // 05 sec 5.4
```

Coordinates: x grows right, y grows up. A tile `(tx, ty)` covers `[tx·U, (tx+1)·U) × [ty·U, (ty+1)·U)`. The player stands at `y = ty·U` on top of solid tile row `ty − 1`.

## 2. Ids

- `Id` = `"sha256:" + 64 lowercase hex`, the SHA-256 of the artifact's RFC 8785 canonical JSON with its own `id` field removed (04 sec 5).
- `FileHash` = `"sha256:" + hex` of raw file bytes.
- Module version strings are semver, e.g. `"mpe-beat/1.0.0"`.

## 3. Audio-side artifacts

| Artifact | Schema | Produced by | Key fields |
|---|---|---|---|
| `AudioMeta` | `audio-meta.schema.json` | ING | file hash, codec, source rate/channels/frames, canonical frame count, `decode_path` (`canonical` or `browser_fallback`), trimmed encoder delay |
| `BeatArtifact` | `beats.schema.json` | BEAT | `tier`, tempo, `beats[]` (samples), `beat_confidence[]`, `beat_intensity[]`, `downbeats[]` (beat indices), `onsets[]`, `free_regions[]`, quality |
| `StructureArtifact` | `structure.schema.json` | STR | `bars[]`, `phrases[]`, `sections[]` with labels, intensity, optional function guess |
| `AnalysisOverride` | `override.schema.json` | user (RT) | ordered list of edit operations (05 sec 10) |
| `FingerprintArtifact` | `fingerprint.schema.json` | FP | params, packed landmark hashes (base64), optional excerpt windows |
| `MatchResult` | `match.schema.json` | FP | matched flag, score, offset in samples, speed in ppm |
| `VersionFeatures` | `version-features.schema.json` | FP | beat-synchronous chroma and timbre, quantized, base64 |
| `AlignmentArtifact` | `alignment.schema.json` | ALN | kind, transposition, tempo ratio, bar pairs, monotone time map anchors |

Array conventions: parallel arrays (`beats`, `beat_confidence`, `beat_intensity`) MUST have equal length. `beats` MUST be strictly increasing. `downbeats` MUST be strictly increasing beat indices.

## 4. Game-side artifacts

| Artifact | Schema | Produced by | Key fields |
|---|---|---|---|
| `PhysicsSpec` | `physics-spec.schema.json` | tileset author | decimal strings in tiles/s, tiles/s², tiles, ms |
| `PhysicsProfile` | `physics-profile.schema.json` | PHY | integers per 09 sec 2; `id` |
| `TilesetManifest` | `tileset-manifest.schema.json` | tileset author | tiles, roles, atlas, autotile, zones, physics |
| `TileRules` | `tile-rules.schema.json` | TS | roles present, module sizes, physics id |
| `GenParams` | `gen-params.schema.json` | user/RT | difficulty 1..5, reroll salt, options |
| `Level` | `level.schema.json` | GEN | collision grid (RLE), spawn, goal, actions (golden schedule), collectibles, checkpoints, zones |
| `VerifyReport` | `verify-report.schema.json` | GEN | pass flag, golden run result, per-action forgiveness, trace hash |
| `Calibration` | `calibration.schema.json` | RT | audio, visual, input offsets in µs |
| `Replay` | `replay.schema.json` | RT | level key, calibration, input events in ticks |
| `ScoreReport` | `score-report.schema.json` | SCO | per-action judgments, totals, grade |
| `LevelShare` | `level-share.schema.json` | RT | embedded AnalysisBundle, fingerprint excerpt, params, tileset reference, expected level key |
| `Diagnostics` | `common.schema.json#/$defs/diagnostics` | all | list of `{level, code, message, path}` |

## 5. Collision grid encoding

`Level.grid` holds `width` × `height` cells, row-major from the bottom row (`origin_ty`) upward, left to right. Cell codes: `0` empty, `1` solid, `2` one-way (solid from above only), `3` hazard (kills on overlap). Encoding: run-length pairs `(code, run)` as unsigned LEB128 bytes, then base64 (RFC 4648, no line breaks). A run never crosses a row end. Decoders MUST reject grids whose decoded cell count differs from `width × height` (`error`, because the level cannot load).

## 6. Rust type sketch (mirrors schemas)

```rust
pub type Sample = i64;   pub type Tick = i64;   pub type Units = i64;
pub struct Diag { pub level: Level3, pub code: &'static str, pub message: String, pub path: String }
pub enum Level3 { Error, Warning, Info }
pub struct Result<T> { pub value: Option<T>, pub diags: Vec<Diag> }   // value is None only if an Error diag exists

pub struct BeatArtifact {
  pub schema: String,               // "mpe.beats/1"
  pub tier: BeatTier,               // Classic | Neural
  pub versions: Versions, pub audio: AudioRef,
  pub tempo_bpm_milli: i64, pub tempo_candidates: Vec<(i64 /*bpm_milli*/, u16 /*permille*/)>,
  pub beats: Vec<Sample>, pub beat_confidence: Vec<u16>, pub beat_intensity: Vec<u16>,
  pub downbeats: Vec<u32>, pub onsets: Vec<(Sample, u16)>, pub free_regions: Vec<(Sample, Sample)>,
  pub quality: BeatQuality, pub diagnostics: Vec<Diag>,
}
pub struct Bar { pub start_beat: u32, pub meter: u8 }
pub struct Phrase { pub start_bar: u32, pub bars: u16 }
pub struct Section { pub start_phrase: u32, pub phrases: u16, pub label: String, pub label_index: u16,
                     pub function_guess: Option<String>, pub intensity: u16, pub boundary_strength: u16 }
pub struct PhysicsProfile { pub run_speed: i32, pub ground_accel: i32, pub ground_decel: i32, pub air_accel: i32,
  pub gravity_up: i32, pub gravity_down: i32, pub gravity_release: i32, pub jump_velocity: i32, pub max_fall: i32,
  pub coyote_ticks: u16, pub jump_buffer_ticks: u16, pub air_jumps: u8, pub hitbox_w: i32, pub hitbox_h: i32 }
pub struct ScheduledAction { pub beat_index: u32, pub tick: Tick, pub kind: ActionKind, pub hold_ticks: u16,
  pub takeoff_x: Units, pub land_tick: Tick, pub land_ty: i32, pub window_early_ticks: u16, pub window_late_ticks: u16 }
```

TypeScript types are generated from the schemas (for example with `json-schema-to-typescript`); do not hand-write them.

## 7. Diagnostics codes

Codes are `MODULE_SNAKE_CASE`, stable across versions, listed in each module's spec. Severity rules shared by all modules:

- `error`: the output cannot exist or would crash, hang or exhaust memory (corrupt file, decoded grid size mismatch, resource caps in 11 sec 8.1).
- `warning`: the output exists but something is unusual or likely unwanted (tempo uncertain, physics out of the recommended range, missing license). The UI shows it with a dismiss button and never blocks play.
- `info`: facts worth logging (fallback path used, override applied).
