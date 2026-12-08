# 11. Community tilesets

Crate: `mpe-tileset` (parse, validate, ids) plus renderer code in `/web`. A tileset controls both the look and the physics of a level, and anyone can make and share one.

## 1. Package format

A tileset is a `.mptiles` file: a ZIP archive (entries stored or deflated) containing

| Entry | Required | Content |
|---|---|---|
| `tileset.json` | yes | manifest (`schemas/tileset-manifest.schema.json`) |
| atlas PNGs | yes, at least one | sprite sheets referenced by the manifest |
| parallax PNGs | no | background layers |
| sound files | no | WAV, FLAC or Ogg Vorbis, decoded with the same decoder as songs (05 sec 2.1) |
| `LICENSE`, `README.md` | no | shown as plain text |

The engine reads entries in memory and never writes them to the file system.

## 2. Three identities

A tileset has three ids, so that a change of art never changes a level:

| Id | Over | Changes when |
|---|---|---|
| `physics_id` | `content_id(PhysicsProfile)`, the normalized integer profile (09 sec 2) | the physics block changes in a way that changes any integer after normalization |
| `rules_id` | `content_id(TileRules)`, the generation block with defaults filled in plus `physics_id` | physics or generation rules change |
| `package_sha256` | SHA-256 of the `.mptiles` bytes | anything changes, art included |

Only `physics_id` and `rules_id` enter `level_key` (01 sec 3). Two tilesets with the same physics and rules produce the same geometry and differ only in skin. Two physics blocks written differently (`"8"` and `"8.0"`) that normalize to the same integers share an id.

Defaults when a block is missing:

- `physics`: the default spec (`vectors/physics.json`, `default_spec`).
- `generation`: `allow_oneway true`, `allow_hazards true`, `platform_min_tiles 2`, `max_rise_tiles 64` (physics decides), `max_drop_tiles 8`, `band_tiles 24`.

## 3. Manifest

Fields (see the schema for types):

- `schema` `"mpe.tileset/1"`, `id` (author-chosen slug), `name`, `version`, `authors`, `license` (SPDX expression recommended), `description`, `homepage`.
- `tile_px`: tile size in pixels (4–256). Atlas rectangles may be larger than one tile for decor.
- `atlases`: PNG files, each with an optional `sha256` that the loader checks (mismatch is a warning).
- `tiles`: each with `key`, `role` (`solid`, `oneway`, `hazard`, `decor`, `background`, `collectible`, `checkpoint`, `goal`, `player`), `atlas`, `rect` or `frames`, `anim`, `fps`, `autotile` (name of an autotile group), `zone`, `weight`, `anchor`.
- `autotile`: named groups with `mode` (`bitmask4` or `blob47`) and `map` from mask to tile key.
- `zones`: named decor themes with `labels`, `min_intensity`, `background`, `tint`.
- `parallax`: background layers with a scroll `factor_permille` and optional `beat_pulse`.
- `physics`: `PhysicsSpec` in human units (09 sec 2).
- `generation`: tile rules (sec 2).
- `decor_example`: an optional small grid of tile keys that teaches the decor solver which tiles sit next to which (sec 7).
- `sfx`: map from event name (`jump`, `land`, `collect`, `checkpoint`, `death`, `goal`) to a sound file.

Unknown fields are kept and ignored with an `info` diagnostic, so newer tilesets still load in older engines.

### 3.1 Minimal example

```json
{
  "schema": "mpe.tileset/1",
  "id": "grassland",
  "name": "Grassland",
  "license": "CC0-1.0",
  "tile_px": 16,
  "atlases": [{"file": "atlas.png"}],
  "tiles": [
    {"key": "ground", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16], "autotile": "ground"},
    {"key": "spikes", "role": "hazard", "atlas": 0, "rect": [16, 0, 16, 16]},
    {"key": "player", "role": "player", "atlas": 0, "frames": [[0,16,16,24],[16,16,16,24]], "anim": "beat"}
  ],
  "physics": {"schema": "mpe.physics-spec/1", "run_speed_tps": "8", "ground_accel_tps2": "120",
              "ground_decel_tps2": "160", "air_accel_tps2": "60", "gravity_up_tps2": "48",
              "gravity_down_tps2": "72", "gravity_release_mult": "3", "jump_height_tiles": "3.5",
              "max_fall_tps": "20", "coyote_ms": "80", "jump_buffer_ms": "100",
              "hitbox_w_tiles": "0.75", "hitbox_h_tiles": "1.5", "air_jumps": 0}
}
```

## 4. Physics block

The physics block is authored in tiles, seconds and milliseconds as decimal strings, so authors think in game terms and the engine converts exactly (09 sec 2). Values outside the recommended ranges load with a warning, because a strange physics feel is a legitimate creative choice. Values that would break the integer simulation are clamped with a warning (09 sec 2.1).

The engine shows the derived feel next to the tileset in the picker: jump height, full-jump distance at run speed, and air time, computed from the profile.

## 5. Autotiling

Each collision cell of a role picks a variant from its autotile group by looking at its neighbours. A neighbour "matches" when it has the same role (`solid` with `solid`, `oneway` with `oneway`). Cells outside the grid count as matching below `origin_ty` and on the left and right edges, and as empty above the top.

- **`bitmask4`**: bits `N = 1, E = 2, S = 4, W = 8`; 16 keys `"0"`..`"15"`.
- **`blob47`**: bits `N = 1, NE = 2, E = 4, SE = 8, S = 16, SW = 32, W = 64, NW = 128`. A corner bit is kept only when both adjacent edge bits are set, which leaves 47 distinct masks. Keys are the reduced mask in decimal.

A missing key falls back to the group's mask `"0"` entry, then to the tile itself, with one `TS_AUTOTILE_GAP` warning per group. Autotiling never changes collision.

## 6. Zones and animation

**Zones.** For each level zone (10 sec 4.1) the renderer picks the tileset zone whose `labels` contain the section label (or its function guess, when present) and whose `min_intensity` is the highest one not above the section intensity. Ties go to the zone name in byte order; no match uses the zone named `default`, then the base tiles. Tiles with a `zone` appear only in that zone; tiles without one appear everywhere.

**Animation.** `anim` sets the frame clock:

| Mode | Frame index |
|---|---|
| `beat` | number of beats passed (from the audio clock, 13 sec 2) mod frame count |
| `half_beat` | number of half beats passed mod frame count |
| `bar` | number of bars passed mod frame count |
| `fps` | `floor(seconds · fps)` mod frame count |
| `none` | first frame |

`beat_pulse` on a parallax layer scales it by `1 + 0.02·max(0, 1 − Δ/0.15 s)` where `Δ` is the time since the last beat. Animation is visual only and is not part of any determinism guarantee.

## 7. Decor solver input

The decor layers are filled by Wave Function Collapse (10 sec 10) [lit: karth2017]. The tileset supplies:

- `decor_example`: `{width, height, cells}` with tile keys or `""` for empty. Two keys may be neighbours horizontally (or vertically) in a level only if they appear so in the example. Without an example, every decor tile may neighbour every other and empty.
- `anchor` per decor tile: `on_ground` (cell directly above a solid or one-way tile), `under_ceiling` (directly below a solid tile), `background` (anywhere empty), `any`.
- `weight` (default 100) for the weighted draw.

## 8. Validation

The loader follows the project rule: warn, don't block. A tileset is rejected only when loading it would crash, hang or exhaust memory.

| Level | When |
|---|---|
| `error` | not a ZIP or corrupt; `tileset.json` missing or not valid JSON; any resource cap in sec 8.1 exceeded |
| `warning` | schema violations in individual fields (the field is ignored); missing roles (the default tileset's art fills them); atlas rectangles out of bounds (clipped); missing autotile keys; physics outside recommended ranges or clamped; missing license; checksum mismatch; unreadable sound file (silent) |
| `info` | unknown fields; unused tiles |

Every warning is shown in the tileset picker, and the player can use the tileset anyway.

### 8.1 Resource caps

| Cap | Value | Reason |
|---|---|---|
| Package size | 64 MB | memory |
| ZIP entries | 4096 | hang |
| Decompressed total | 256 MB | memory |
| Single entry decompressed | 64 MB | memory |
| Per-entry compression ratio | 200 : 1 | zip bombs |
| PNG width and height | 16384 px each | memory, GPU limits |
| Decoded pixels across all PNGs | 64 megapixels | memory (256 MB RGBA) |
| `tileset.json` | 4 MB, nesting depth 64 | hang |
| Tiles | 65 536 | memory |
| Entry names | UTF-8, ≤ 255 bytes, no absolute paths, no `..` | safety |

## 9. Security

- No code of any kind: no scripts, shaders, HTML or SVG. Images are PNG only, decoded by a memory-safe Rust PNG decoder.
- Text fields render as plain text.
- `homepage` is shown as text and opens only after the player confirms.
- Tilesets cannot reach the network, the file system or other tilesets.

## 10. Sharing

There is no server and no account. Three ways to get a tileset:

1. **File:** drag and drop, file picker, or the PWA share target.
2. **URL:** any `https://` link to a `.mptiles` file. The client downloads it within the size cap, checks the hash when the link came from an index, and caches it by `package_sha256` in the browser's storage.
3. **Community index [design]:** a static `index.json` hosted on free static hosting such as GitHub Pages, listing `name`, `authors`, `license`, `url`, `package_sha256`, `physics_id`, `rules_id` and a preview image URL. The app can follow several indexes; the player adds them by URL. Where to host the first index is Ashton's call and no repository has been created.

A shared level (13 sec 6) embeds the physics spec and tile rules, so the recipient regenerates the identical geometry even without the tileset, and sees it with the default art until the tileset is installed. If the share names a tileset URL, the app offers to fetch it.

## 11. Default tileset

The app ships one tileset with the default physics and original CC0 art (to be made; not part of this spec).

## 12. Tests

TS-01..10 in 15.
