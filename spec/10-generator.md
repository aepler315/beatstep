# 10. Level generator

Crate: `mpe-gen`. Input: `BeatArtifact`, `StructureArtifact`, optional `AnalysisOverride`, `PhysicsProfile`, `TileRules`, `GenParams`, and for live versions an optional `AlignmentArtifact` plus the reference level. Output: `Level` (`schemas/level.schema.json`) and a `VerifyReport` (`schemas/verify-report.schema.json`).

The generator follows the rhythm-group idea from the platformer PCG literature, where a level is built from groups of player actions with timing first and geometry second [lit: smith2009rhythm] [lit: smith2010launchpad] [lit: compton2006]. The difference here is that the rhythm comes from the song, the geometry search is a small constraint problem in the style of Tanagra's beat-based constraints [lit: smith2011tanagra], and every level is proven playable by running the real physics (09).

## 1. Guarantees

| ID | Guarantee | Checked by |
|---|---|---|
| G1 | Determinism: same `level_key` gives a byte-identical `Level` | DET tests, GEN-01 |
| G2 | The golden path (hold right, press jump at each action tick for `hold_ticks`) reaches the goal without dying | sec 8.1 |
| G3 | Every judged action succeeds for every takeoff tick in `[tick − window_early_ticks, tick + window_late_ticks]`, and for holds from `hold_ticks − hold_tol` to full hold | sec 8.2 |
| G4 | No softlocks: from every reachable standing segment the goal is reachable or the player can die and respawn | sec 8.3 |
| G5 | Off-beat play always works: geometry is static, so a player who stops, waits and jumps from any spot the reachability graph covers still progresses | follows from G4 |
| G6 | Same section label gives a recognizably similar layout (same motif), with bounded variation on repeats | sec 3.5, GEN-07 |

## 2. Time and space

### 2.1 The runner model

On the golden path the player holds right from `start_tick` to the end. Horizontal velocity reaches `run_speed` after `ceil(run_speed / ground_accel)` ticks (16 for the default profile) and then never changes, because air control accelerates toward the same target. So the golden horizontal position is a fixed function of time:

```
X(t) = golden x position at tick t, from simulating a flat run from start_tick (09 sec 3)
X(t) = X(t_s) + run_speed · (t − t_s)      for t ≥ t_s = start_tick + accel ticks
```

A jump changes only the vertical motion. Jumping early or late by `e` ticks shifts the whole flight by `e` ticks and `e·run_speed` units, and the player is back on `X(t)` the moment they land. Timing errors therefore do not accumulate. This is what makes forgiveness windows convertible to space (sec 6).

At the default profile and 120 BPM, one beat is 120 ticks and `120 × 2185 / 65536 ≈ 4.0` tiles.

### 2.2 Musical times

- Beat ticks: `T_b = sample_to_tick(beats[b])` (03 sec 2).
- Half and quarter beats: `sample_to_tick(beats[b] + round_div(k·(beats[b+1] − beats[b]), n))` for `n ∈ {2, 4}`, `k ∈ 1..n−1`.
- Metrical weight `μ` (permille) of a grid point: downbeat 1000; beat at the middle of an even meter 750; other beats 500; half beat 250; quarter beat 125.

### 2.3 Layout constants [design]

| Name | Value |
|---|---|
| `floor_ty` (base standing row) | 4 |
| grid `origin_ty` | 0 |
| grid height | `band_tiles + 12` |
| `kill_y` | `−2·U` |
| intro run | first action no earlier than `start_tick + max(2 s, one bar)` |
| outro run | 3 s of flat ground after the goal |
| landing pad | ≥ 1 beat of flat ground at every section start (holds the checkpoint) |

## 3. The plan (physics-independent)

The plan decides **when** actions happen and **what kind** they are. It draws only from `gen/plan` and `gen/motif`, which are seeded from `plan_key` (01 sec 3, 04 sec 4). A change of tileset physics keeps the plan and rebuilds only geometry.

### 3.1 Difficulty table [design]

| | d1 | d2 | d3 | d4 | d5 |
|---|---|---|---|---|---|
| Window `W` (each side) | 220 ms | 180 ms | 150 ms | 120 ms | 90 ms |
| Max action rate `ρ` | 1.0/s | 1.5/s | 2.0/s | 2.6/s | 3.2/s |
| Grid | beats, every other beat above 140 BPM | beats | beats; half beats when section intensity ≥ 700 | half beats | half beats; quarter beats on onsets with salience ≥ 900 |
| Hold tolerance `hold_tol` | 24 ticks | 18 | 12 | 8 | 4 |
| Pits (`lethal_pits: auto`) | never lethal | never lethal | lethal when section intensity ≥ 500 | lethal | lethal |
| Hazards | none | ground only | ground | ground and one-way gaps | all |
| Max rise per jump | 2 tiles | 3 | physics max | physics max | physics max |
| Air jumps used (if profile allows) | no | no | no | yes | yes |

`GenParams.forgiveness_ms`, when present, replaces `W`. `lethal_pits: never|always` overrides the row. Values outside the table are allowed; the generator warns `GEN_PARAM_UNUSUAL` and proceeds.

### 3.2 Candidate grid per section

For each section `s` the grid `Γ_s` is the set of grid points from the difficulty row inside the section's time span, excluding the landing pad (first beat). Sections with `free_play` and beats inside `free_regions` use the free-play rules (sec 4.4).

### 3.3 Salience and selection

For each grid point `g`:

```
o(g)  = onset strength at g: max onset envelope within ±20 ms, as a rank percentile in the song (permille)
I(g)  = beat_intensity of the beat containing g (permille)
S(g)  = round_div(500·μ(g) + 350·o(g) + 150·I(g), 1000)        (permille)
```

Target count for section `s` with duration `D_s` seconds (as a rational from samples):

```
ρ_eff = ρ · (400 + 600·I_s/1000) / 1000           (I_s = section intensity)
n_s   = floor(ρ_eff · D_s)
```

Selection: sort `Γ_s` by `(−S(g), g.tick)`, take points greedily, skipping any point closer than `Δmin` to an already chosen one, until `n_s` points are chosen. `Δmin = max(ceil(R / ρ), min_flight + 2)` ticks, where `min_flight` is the landing tick of the 1-tick-hold jump at `Δy = 0` (74 ticks for the default profile, vector `landing_tick_same_height_tap`). No randomness is used here, so the rhythm is a pure function of the music.

### 3.4 Rhythm groups

Consecutive chosen points within one phrase form a rhythm group [lit: smith2009rhythm]. Between groups the generator keeps at least one beat of flat running, so the player gets a breath at every phrase boundary. If a phrase has more than `ceil(ρ_eff · 8)` chosen points, the lowest-salience point nearest its middle is dropped and the rest form two groups.

### 3.5 Motifs

A **motif** is a map from phrase-relative slot `(bar offset, grid position in bar)` to a **verb** and a **height class** `↑ / → / ↓`. Verbs (sec 5.1): `gap`, `rise`, `fall_gap`, `hop_hazard`, `drop`, `air_jump`.

- One motif per section label, drawn with `derive_seed(plan_key, "gen/motif", label_index · 256)`. For each slot, draw a verb from the difficulty row's weights (table below), then a height class with weights `↑ 35, → 30, ↓ 35`.
- A repeat of a label (`repeat_index = r > 0`) uses the base motif plus variation drawn from `derive_seed(plan_key, "gen/motif", label_index · 256 + r)`: for each block of 4 slots, with probability `150 + 50·d` permille change one slot's height class or swap `gap ↔ hop_hazard`. At most one change per block, so repeats stay recognizable.
- A slot that a repeated phrase uses but the motif lacks (because the rhythm differs) is drawn fresh from the same variation stream.

Verb weights [design]:

| Verb | d1 | d2 | d3 | d4 | d5 |
|---|---|---|---|---|---|
| `gap` | 60 | 45 | 35 | 30 | 25 |
| `rise` | 25 | 25 | 25 | 20 | 20 |
| `fall_gap` | 15 | 15 | 15 | 15 | 15 |
| `hop_hazard` | 0 | 15 | 20 | 20 | 20 |
| `air_jump` | 0 | 0 | 0 | 10 | 15 |
| `drop` (unjudged) | 0 | 0 | 5 | 5 | 5 |

A verb whose prerequisites fail (hazards not allowed by `TileRules`, `air_jumps = 0`) gets weight 0. `drop` is placed only on slots with `S(g) < 500`, because it asks for no input.

## 4. Sections in the level

### 4.1 Zones

Each section becomes a zone `[tx0, tx1)` spanning `col(X(section start tick))` to `col(X(next section start tick))`, with its `label`, `intensity` and `free_play` flag. Tilesets use zones to switch decor (11 sec 6).

### 4.2 Checkpoints

One checkpoint per section on its landing pad, at the column of `X(T_first beat)`, with `sample = beats[first beat]`. Respawn behaviour is in 13 sec 4.

### 4.3 Start and goal

`start_tick = sample_to_tick(beats[0]) − R` clamped to `≥ 0` (one second of lead-in when the song allows). Spawn at `(X(start_tick), floor_ty·U)`. The goal sits at `X(T_end)` where `T_end = sample_to_tick(last beat + one beat period)`, on flat ground followed by the outro run.

`end_policy`: `loop_last_phrase` (default) tells the runtime to loop the last phrase's audio until the player touches the goal; `stop_at_song_end` ends the run at song end; `silence` keeps playing with no music. The geometry is the same for all three.

### 4.4 Free play

In free-play sections and free regions the generator still places obstacles so the level stays interesting, but it does not beat-lock them:

- grid = every second beat if beats exist there, otherwise one point per `max(1 s, Δmin)`;
- windows `W` = 400 ms each side, platforms at least 4 tiles;
- actions are emitted with `subdivision` absent and the zone flagged `free_play`; scoring does not judge them (12 sec 3).

## 5. Geometry

Geometry draws from `derive_seed(level_key, "gen/geometry", section_index)`.

### 5.1 Verbs as tile templates

All templates start with the player on a platform at row `ty` (standing on solid row `ty − 1`). `Δy` is the height change in tiles.

| Verb | Shape | Input |
|---|---|---|
| `gap` | platform ends, empty columns down to the kill plane (or a 1-tile trench if pits are not lethal), platform resumes at `ty + Δy`, `Δy ∈ [−2, 2]` | jump |
| `rise` | wall of height `Δy ≥ 1` with no gap; landing on top | jump |
| `fall_gap` | gap with `Δy ≤ −1` | jump |
| `hop_hazard` | hazard tiles on the walking row for `k` columns, ground continues at the same height (`Δy = 0`) | jump |
| `drop` | platform ends and the next platform starts in the next column at `ty + Δy`, `Δy ≤ −1`; the player walks off | none |
| `air_jump` | wide gap that needs the second jump, `Δy ∈ [−2, 2]` | jump, then air jump |

Optional variation when `TileRules.allow_oneway`: a `rise` landing may be a one-way platform with open space under it.

### 5.2 Variables per action

For action `i` at tick `t_i` on row `ty_i`:

- verb `v_i` (from the motif, overridable by the search),
- height change `Δy_i`,
- hold `h_i` and landing tick `ℓ_i` (from the jump solver),
- takeoff platform end column `e_i` and landing platform start column `a_i`,
- hazard length `k_i` (for `hop_hazard`).

### 5.3 Beat-locked jump solver

Given takeoff tick `t_i`, the solver picks a **landing target** `τ_i`: the latest grid tick `≤ t_{i+1}` (or `t_i + 2 beats` for the last action of a group) whose flight `τ_i − t_i` lies in `[min_flight, max_flight(Δy_min)]`. It then calls

```
(h_i, Δy_i, ℓ_i) = solve_beat_jump(profile, τ_i − t_i, dy_min)      (reference/physics_ref.py)
```

which searches holds `1..H` and heights `Δy ∈ [dy_min, dy_max]`, minimizing `|ℓ − τ|`, ties by larger hold, then smaller `|Δy|`, then higher `Δy`. The verb's height class restricts the `Δy` range (`↑`: `Δy ≥ 1`; `→`: `Δy = 0`; `↓`: `Δy ≤ −1`), and the tile rules and difficulty row cap it.

If `|ℓ_i − τ_i| > 8` ticks the landing is off the grid. That is accepted (landings are a musical nicety; takeoffs are what the player times), but the search first tries the next earlier grid tick as `τ_i`.

Vector checks (`vectors/physics.json`, default profile): 120 BPM one beat, target 116 → `(87, 3, 116)`; two beats, target 236 → `(88, −6, 236)`; 90 BPM two beats, target 316, `dy_min = −8` → `(92, −8, 263)`, which lands 53 ticks early and shows the fallback.

The continuous form in 09 sec 5.1 explains the shape: a longer target flight at fixed launch speed means a lower landing, `Δ(T) = H_a − ½ g_d (T − t_a)²`.

### 5.4 Constraints

Positions use the runner model. For action `i` with early and late windows `E_i`, `L_i` ticks (sec 6), let the landing span be the earliest and latest landing ticks over all tested inputs (takeoff `t_i + e` for `e ∈ [−E_i, L_i]`, holds `h_i − hold_tol .. H`), giving `[ℓ_i^−, ℓ_i^+]`.

| ID | Constraint |
|---|---|
| C1 | Band: `floor_ty ≤ ty_i ≤ floor_ty + band_tiles − hitbox height in tiles − 2` |
| C2 | Reach: `Δy_i ≤ min(max_rise, rule max_rise_tiles, difficulty cap)` and `Δy_i ≥ −min(max_drop, rule max_drop_tiles)` |
| C3 | Clearance: every tested trajectory's swept hitbox avoids solid and hazard cells, except the landing surface |
| C4 | Platform width: every platform is at least `platform_min_tiles` columns |
| C5 | Window coverage: the takeoff platform extends to `col(X(t_i + L_i))` or further, and the landing platform covers columns `col(X(ℓ_i^−))` through `col(X(ℓ_i^+) + hitbox_w − 1)` |
| C6 | Sequencing: `ℓ_i^+ ≤ t_{i+1} + L_{i+1}`, and the early window of `i+1` is cut to what the jump buffer can absorb (sec 6.2) |
| C7 | Hazards never sit inside any landing span or takeoff span, and only where `TileRules.allow_hazards` |

C3 and C5 together are why off-beat play works: any takeoff in the window, and any reasonable hold, lands on solid ground.

### 5.5 Search

Per section, actions are assigned in order with chronological backtracking:

```
solve_section(s):
  for each action i in s, in order:
     candidates = [motif choice] + shuffle(other verbs × height classes allowed)   // gen/geometry stream
     try candidates in order; for each: run the jump solver, compute spans, check C1–C7
     on success: commit the tiles for this action, push state
     on failure of all candidates: pop to action i−1 and try its next candidate
  budget: 2000 candidate checks per section
  if the budget runs out: from the first failing action, replace verbs by `gap` with Δy = 0 and the
     widest legal platforms (always satisfiable on flat ground), emit warning GEN_FALLBACK
```

`Δy = 0` gaps with a one-beat flight always satisfy C1–C7 when the window fits between actions, so the fallback terminates. Ordering ties use the stream, so the result is deterministic.

### 5.6 Air jumps

Used only when the profile has `air_jumps > 0` and the difficulty row allows it. The second press happens at the next grid tick inside the flight. The solver searches the first hold `h₁ ∈ {H}`, the second press tick from the grid and the second hold `h₂ ∈ 1..H` by simulation from the table state at the second press. The action list gets two entries: `jump` and `air_jump`. Window rules apply to each press. This part is **[speculative]** in tuning: test it on players before raising the verb weight.

## 6. Forgiveness windows

### 6.1 From time to space

`W` ms (difficulty row) becomes `W_t = round_div(W·R, 1000)` ticks on each side. A takeoff `e` ticks off the beat happens at `X(t_i) + e·run_speed`, so the takeoff platform must reach `L_i·run_speed` units past the golden takeoff point and the landing platform must stretch `(E_i + L_i)·run_speed` plus the hold spread. At d3 and 120 BPM, `W_t = 36`, which is about 1.2 tiles each side.

### 6.2 Effective windows

- `L_i = W_t`, reduced if needed so the late landing still precedes the next action's late edge (C6).
- `E_i = min(W_t, (t_i − ℓ_{i−1}^+) + jump_buffer_ticks)`. A press while still airborne from the previous jump fires on landing if it falls within the jump buffer (09 sec 3), so it still counts. Presses earlier than that are ignored by the physics, which is why the window is cut.
- Both are stored on each action as `window_early_ticks` and `window_late_ticks`, so scoring and the replay checker read them back.

The coyote time is extra forgiveness on top of `L_i`; the constraints never rely on it.

### 6.3 Non-lethal pits

When pits are not lethal, a gap has a floor 1 tile below the lower of the two platforms. A player who misses falls in, loses time and jumps out. The softlock check (sec 8.3) confirms that the trench can be left; if not, the generator inserts a 1-tile step block in the trench and checks again.

## 7. Live versions

When the user generates a level for a live recording and a `version` alignment to a studio song exists (08), they can choose to keep the studio level's feel:

1. The live plan is computed normally (sec 3), so actions follow the live beats.
2. For each live action whose bar is aligned to a studio bar (alignment state `M`), find the studio action in the corresponding bar and slot. If one exists, copy its verb and height class into the live motif slot.
3. Labels map through the alignment's label map, so a live chorus uses the studio chorus motif even where the bars are not aligned.
4. Bars that are gaps in the alignment (new live material) use fresh motif slots from the live `plan_key` stream.
5. Geometry is solved for the live tempo with the usual solver, so holds and platform lengths fit the live timing.

`Level.inputs` gains `alignment_id` and `reference_level_key`; both enter `level_key`. Diagnostics report the share of actions transferred (`GEN_TRANSFER_RATE`, info).

For a `recording` alignment (same performance, different file) nothing is transferred: the shared analysis bundle already gives the identical level (01 sec 1).

## 8. Verification

The verifier uses `mpe-physics` exactly as the game does. Results go into `VerifyReport`.

### 8.1 Golden path

Script: right held from `start_tick`; jump held for `[t_i, t_i + h_i)` for each judged action (and the second press for air jumps). Simulate to the goal. Pass if the player touches the goal column without `dead`, and every action's landing tick equals its stored `land_tick` and row equals `land_ty`. The trace hash (SHA-256 over rows `[tick, x, y, vx, vy, grounded, dead]` as big-endian i64) goes into the report.

### 8.2 Window sweep

For each judged action, using the golden state snapshot at tick `t_i − E_i` (the player is still on the takeoff platform):

- every takeoff offset `e ∈ [−E_i, L_i]` at hold `h_i`,
- offsets `{−E_i, 0, L_i}` at holds `max(1, h_i − hold_tol)` and `H`.

Each run must land on row `land_ty` without dying, then the sweep stops. Cost: about `2·W_t + 7` runs of ≤ 300 ticks per action, roughly 20 million ticks for a 300-action level at d1, within budget (14 sec 5.7).

### 8.3 Softlocks

Build the reachability graph (09 sec 6). Every segment reachable from spawn must reach the goal segment or be a lethal dead end. A segment that is neither is a softlock: the generator repairs it.

### 8.4 Repair

On a failure at action `i`, mark that candidate as rejected and re-run `solve_section` from `i` (sec 5.5). Up to 8 repairs per section; then the section falls back to flat gaps (`GEN_FALLBACK`). If the level still fails verification, the generator returns it with `warning GEN_UNVERIFIED` and the failing action indexes; the player can still play it. This is the only case where a level ships with G2–G4 unproven, and the acceptance tests require it never to happen on the corpus (GEN-05).

## 9. Collectibles

From `derive_seed(level_key, "gen/collectibles", 0)`. Candidates are onsets not used by actions with onset rank ≥ 600. Each is placed at `(X(t_onset), y_golden(t_onset) + U/2)`, so following the golden path collects them on the beat. Density cap: `ρ_eff` per second. Candidates inside hazard cells or within 1 tile of a hazard are dropped. Ties in thinning are broken by the stream. Skipped entirely when `GenParams.collectibles = false`.

## 10. Skin

The collision grid is fixed by sec 5. The look is added afterwards from `derive_seed(level_key, "gen/skin", section_index)`:

1. Collision tiles get autotile variants by neighbour bitmask (11 sec 5).
2. Decor layers (background, foreground props) are filled by a simple-tiled Wave Function Collapse solver over the tileset's decor adjacency rules [lit: karth2017]. Cell choice: lowest entropy, ties by smallest index; tile choice: weighted draw from the stream. A contradiction restarts the section with stream index `section_index + 65536·attempt`, at most 4 attempts, then fills with the tileset's base decor and warns `SKIN_FALLBACK`.
3. Decor never changes collision. Changing tileset art changes only this step.

## 11. Pseudocode

```
generate(beats, structure, override, profile, rules, params, alignment?, ref_level?):
  plan_key, level_key = keys(...)                                   // 01 sec 3
  X = runner_model(profile, start_tick)                             // sec 2.1
  plan = []
  for s in sections:
     grid = candidate_grid(s, params.difficulty)                    // sec 3.2
     pts  = select_by_salience(grid, s)                             // sec 3.3
     groups = rhythm_groups(pts, s.phrases)                         // sec 3.4
     motif = motif_for(s.label_index, s.repeat_index, plan_key)     // sec 3.5
     if alignment: motif = transfer(motif, s, alignment, ref_level) // sec 7
     plan.append((s, groups, motif))
  tiles = TileGrid(); actions = []
  lay_intro(tiles, X)
  for (s, groups, motif) in plan:
     lay_landing_pad(tiles, s); add_checkpoint(s)
     if s.free_play: solve_free(s, ...)                             // sec 4.4
     else: solve_section(s, groups, motif, tiles, actions)          // sec 5.5
  lay_goal_and_outro(tiles, X)
  report = verify(tiles, actions, profile)                          // sec 8
  repair_until_ok(report, ...)                                      // sec 8.4
  collectibles = place_collectibles(...)                            // sec 9
  skin = skin_layers(tiles, zones, tileset)                         // sec 10 (not part of Level ids)
  return Level{...}, report
```

## 12. Diagnostics

`GEN_PARAM_UNUSUAL` warning · `GEN_UNSUPPORTED_PARAM` warning (`rhythm_hazards`, reserved for a later version and ignored in v1) · `GEN_FALLBACK` warning · `GEN_UNVERIFIED` warning · `GEN_TRANSFER_RATE` info · `SKIN_FALLBACK` warning · `GEN_TOO_LONG` error only when the grid would exceed the 1 000 000-column cap (memory).

## 13. Tests

GEN-01..12 in 15. Benchmarks in 14 sec 5.7.
