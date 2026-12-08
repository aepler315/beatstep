# 02. Glossary

**Action.** A player input the level is built around: a jump press (v1), plus later dash or slam. Each scheduled action has a beat it belongs to.

**Action grid.** The set of musical times at which a section may schedule actions, chosen per section from beats, half-beats or every other beat (10 sec 4).

**Activation.** A per-frame value in [0, 1] (stored quantized) saying how likely a beat (or downbeat) is at that frame.

**AnalysisBundle.** BeatArtifact + StructureArtifact (+ optional AnalysisOverride and AlignmentArtifact). Integer-only, shareable, the only audio-derived input the generator sees.

**AnalysisOverride.** A user edit to the analysis (double or halve tempo, shift the bar phase, move a section boundary, mark a section as free play). Stored as a patch and hashed into the level key.

**Bar.** The span from one downbeat to the next. Its meter is the number of beats in it.

**Beat.** A tactus pulse time, stored as a sample index at 22 050 Hz.

**Beat-locked jump.** A jump whose takeoff falls on a beat tick on the golden path and whose landing height is chosen so the flight lasts a target number of ticks (10 sec 5.3).

**Canonical audio.** Mono, 22 050 Hz, 32-bit float PCM produced by the deterministic ingest path. All analysis runs on it.

**Checkpoint.** A respawn point placed at a section or phrase start; respawning seeks the music to one bar before it.

**Content id.** `sha256:` plus the lowercase hex SHA-256 of an artifact's canonical JSON.

**Diagnostics.** List of `{level: error|warning|info, code, message, path}` attached to a result. Only `error` stops anything.

**Downbeat.** The first beat of a bar.

**Forgiveness window.** The span of takeoff times, earlier and later than the golden takeoff tick, from which a jump still succeeds. Expressed in ms; converted to space as `run_speed × window` (10 sec 6).

**Golden path.** The run a perfect player makes: hold right from song start and press jump exactly on each scheduled action tick, holding for the scheduled number of ticks. The generator builds the level so this run succeeds and hits every action on its beat.

**Intensity.** A per-beat integer in 0..1000 from loudness and onset density, ranked within the song.

**Level key.** Content id over everything that determines a level (01 sec 3). Root of all generator randomness.

**Motif.** The reusable choice sequence (action slots, action types, relative heights, hold lengths) generated for a section label. Repeated sections replay their label's motif, so repeats in the music become repeats in the level.

**Onset envelope.** A per-frame novelty curve that rises at note attacks (spectral flux variant).

**Phrase.** A run of bars, normally 4 or 8, inside one section.

**PhysicsProfile.** Integer physics parameters (units per tick) produced by normalizing a tileset's authored PhysicsSpec.

**PhysicsSpec.** Human-authored physics in a tileset: decimal strings in tiles per second, tiles, and milliseconds.

**Recording identity.** "Same recording": the same master audio regardless of encoding, trim or volume. Established by fingerprinting (07).

**Section.** A run of phrases with one label (A, B, C ...), such as verse or chorus. Labels mark repetition; function names (verse, chorus) are optional guesses.

**Skin.** The visual mapping from collision tiles and roles to tileset art. Changing it never changes collision.

**Tick.** One physics step, 1/240 s.

**Tile.** One grid cell of the collision map. 1 tile = 65 536 units.

**TileRules.** The subset of a tileset that can change level geometry: roles available (one-way platforms, hazards), module sizes and the physics profile id.

**Unit.** The integer length unit of physics: 1/65 536 of a tile.

**Version identity.** "Same composition": a live take and a studio take of one song. Established by version features and bar alignment (07 sec 8, 08).
