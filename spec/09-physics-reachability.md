# 09. Physics and reachability

Crate: `mpe-physics`. Everything here is integer arithmetic. The executable reference is `reference/physics_ref.py`; test vectors are in `vectors/physics.json`.

## 1. Why integer physics

The generator promises that the golden path works and that every jump has a forgiveness window. That promise is only checkable if the verifier and the player's game run the **same** simulation. Integer state with a fixed tick order makes the game, the verifier and replays agree on every machine, and avoids the classic drift of float physics across platforms.

## 2. Profile normalization

A tileset authors `PhysicsSpec` in human units as decimal strings (11 sec 4). `normalize()` converts them exactly (04 sec 6), with `U = 65 536` units per tile and `R = 240` ticks/s:

| Profile field | From | Formula |
|---|---|---|
| `run_speed`, `max_fall` | tiles/s | `round_div(num·U, den·R)` |
| `ground_accel`, `ground_decel`, `air_accel`, `gravity_up`, `gravity_down` | tiles/s² | `round_div(num·U, den·R²)` |
| `gravity_release` | multiplier of `gravity_up` | `round_div(gravity_up·num, den)` |
| `coyote_ticks`, `jump_buffer_ticks` | ms | `round_div(num·R, den·1000)` |
| `hitbox_w`, `hitbox_h` | tiles | `round_div(num·U, den)` |
| `air_jumps` | integer | as is |
| `jump_velocity` | `jump_height_tiles` | smallest integer `v ≥ 1` whose discrete full-hold apex (sec 3, gravity `gravity_up`) is `≥ round_div(num·U, den)` (binary search) |

The `PhysicsProfile` artifact (`schemas/physics-profile.schema.json`) holds these integers plus `schema: "mpe.physics/1"`, `units_per_tile: 65536` and `tick_hz: 240`; `physics_id` is its content id. Default profile (vector, integer fields only): `run_speed 2185, ground_accel 137, ground_decel 182, air_accel 68, gravity_up 55, gravity_down 82, gravity_release 165, jump_velocity 5051, max_fall 5461, coyote_ticks 19, jump_buffer_ticks 24, air_jumps 0, hitbox_w 49152, hitbox_h 98304`. In human terms: run 8 tiles/s, full jump 3.5 tiles high, full-hold rise 92 ticks (0.38 s), same-height flight 167 ticks (0.70 s) covering about 5.6 tiles; a tap jump rises about 1.2 tiles.

### 2.1 Guard rails (warn, clamp only where needed)

| Condition | Action |
|---|---|
| `gravity_up` or `gravity_down` < 1 after rounding | clamp to 1, `warning PHY_CLAMPED` (0 would make apex search loop forever) |
| any velocity or acceleration > 2^24 units/tick | clamp, `warning PHY_CLAMPED` (overflow safety) |
| `run_speed` = 0 | allowed, `warning PHY_NO_RUN` (generator makes a vertical-only level of free play) |
| value outside the recommended range below | allowed, `warning PHY_OUT_OF_RANGE` naming the field |

Recommended ranges **[design]**: run 3–20 tiles/s; jump height 1.5–8 tiles; gravity up 10–200 tiles/s²; gravity down ≥ ½ gravity up; release multiplier 1–6; max fall 5–60 tiles/s; coyote 0–200 ms; buffer 0–250 ms; hitbox 0.25–1.0 tiles wide, 0.5–3 tiles tall; air jumps 0–2.

## 3. Tick (normative order)

State: `x, y: i64` units (bottom-left of hitbox), `vx, vy: i32`, `grounded: bool`, `coyote, buffer: u16`, `air_left: u8`, `dead: bool`, `prev_jump_held: bool`. Input per tick: `left, right, jump_held`.

```
1. jump_edge = jump_held && !prev_jump_held;  prev_jump_held = jump_held
2. horizontal:  dir = right − left;  target = dir·run_speed
                a = grounded ? (dir ≠ 0 ? ground_accel : ground_decel) : air_accel
                vx moves toward target by at most a
3. jump:        if jump_edge: buffer = jump_buffer_ticks + 1
                if buffer > 0:
                   if grounded or coyote > 0:  vy = jump_velocity; grounded = false; coyote = 0; buffer = 0
                   elif jump_edge and air_left > 0: vy = jump_velocity; air_left −= 1; buffer = 0
                if buffer > 0: buffer −= 1
4. gravity:     if !grounded: g = vy > 0 ? (jump_held ? gravity_up : gravity_release) : gravity_down
                              vy = max(vy − g, −max_fall)
5. move x (swept, sec 4), then move y (swept, sec 4) → landed?
6. ground:      grounded = landed or (vy ≤ 0 and standing on a solid/one-way tile)
                if grounded: vy = 0; air_left = air_jumps; coyote = coyote_ticks
                elif it was grounded before this tick: coyote = coyote_ticks
                elif coyote > 0: coyote −= 1
7. death:       dead if y < kill_y or the hitbox overlaps a hazard tile
```

Jump-cut (variable height) comes from `gravity_release` applying while rising with the button up. This is the common platformer approach of shortening a jump when the button is released; the generator uses it to control flight time (10 sec 5.3).

## 4. Swept tile collision

Tiles are axis-aligned unit cells (03 sec 1). Hitbox `[x, x+w) × [y, y+h)`. `col(v) = floor(v / U)` (floor division, also for negatives).

- **Move x, `dx > 0`:** for columns `c` from `col(x+w−1)+1` to `col(x+w−1+dx)` in order, if any solid tile `(c, r)` for rows `r` in `col(y)..col(y+h−1)`: set `x = c·U − w`, `vx = 0`, stop. Else `x += dx`. Mirror for `dx < 0`.
- **Move y, `dy < 0`:** for rows `r` from `col(y)−1` down to `col(y+dy)`: if any solid or one-way tile in the hitbox's columns: `y = (r+1)·U`, `vy = 0`, landed. Else `y += dy`.
- **Move y, `dy > 0`:** for rows from `col(y+h−1)+1` up to `col(y+h−1+dy)`: if any solid tile (one-ways are passable from below): `y = r·U − h`, `vy = 0`.

Sweeping every crossed cell means no tunneling at any speed. One-way tiles behave correctly because they are tested only when moving down and the sweep starts at the current bottom row.

## 5. Jump tables

For each hold length `h ∈ 1..H` (`H = full_hold_ticks`, the ticks until a held jump stops rising), simulate a jump from flat ground at full run speed with no collision, recording `(dx(t), dy(t), vy(t))` for `t = 1, 2, …` until `dy < −(max_drop + 2)` tiles. Store as `JumpTable { hold → Vec<(dx, dy, vy)> }`. Memory for the default profile: `92 holds × ~300 ticks × 3 × i32 ≈ 330 KB`; compute lazily per hold.

**Landing tick** `L(h, Δy)` = first `t` after the apex with `dy(t) ≤ Δy·U`. The world stops the body exactly on the platform top that tick, so `L` is the tick at which the player is standing again.

### 5.1 Continuous approximation (for design reasoning only)

With launch speed `v`, rising gravity `g_u`, falling gravity `g_d` and full hold:

```
apex height        H_a  = v² / (2·g_u)
time to apex       t_a  = v / g_u
flight to height Δ T(Δ) = t_a + sqrt( 2·(H_a − Δ) / g_d ),            Δ ≤ H_a
landing height for a target flight T:   Δ(T) = H_a − ½·g_d·(T − t_a)²,  T ≥ t_a
horizontal distance  D(T) = v_x · T
```

`Δ(T)` is the heart of beat locking: given a flight time set by the music, it gives the platform height. Actual geometry comes from the discrete tables alone; these formulas are for reasoning about the design.

## 6. Reachability

### 6.1 Standing segments

A standing segment is a maximal horizontal run of columns at height `ty` where tile row `ty − 1` is solid or one-way and the cells `[ty, ty + ceil(h/U))` are empty, and which is at least `ceil(w/U)` columns wide.

### 6.2 Edges

From segment `A` to `B`, `A → B` exists if some takeoff column in `A`, some hold `h` and horizontal policy `p ∈ {run right, run left, walk off right, walk off left}` yields a trajectory (from the jump table, or the walk-off table which is the `h = 0` fall) whose body lands on `B` without crossing solid tiles, hazards or the ceiling, checked by full simulation (sec 3–4) from that takeoff. Only these four policies are explored, so the graph under-approximates true reachability (a skilled player can do more). That is the safe direction: every edge the verifier finds is real.

### 6.3 Use

- Golden path: verified by full simulation of the scripted inputs (10 sec 8.1).
- Softlock check: every segment reachable from spawn MUST either reach the goal segment in the graph, or be a lethal dead end (falling from it leads to death and respawn). A segment from which the player can neither progress nor die is a softlock (10 sec 8.3).

## 7. Performance

One tick is a handful of integer ops plus a few hash-set lookups; the Rust implementation SHOULD run ≥ 20 million ticks per second natively and ≥ 5 million in WebAssembly **[design]** using a dense per-column bitset for collision.

## 8. Diagnostics

`PHY_CLAMPED` warning · `PHY_OUT_OF_RANGE` warning · `PHY_NO_RUN` warning.

## 9. Tests

PHY-01..10 in 15, including the vector checks against `vectors/physics.json` (default profile, apex, landing ticks, beat-jump solves, golden trace hash and takeoff window).
