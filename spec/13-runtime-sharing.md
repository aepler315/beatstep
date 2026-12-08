# 13. Runtime, playback and sharing

Code: `/web` (TypeScript app shell, renderer, input, audio) calling `mpe-wasm` (simulation, scoring, analysis, generation). This file fixes how the game keeps music, physics and screen in step, and how a level travels between players without the audio.

## 1. Threads

| Thread | Work |
|---|---|
| Main | input, audio scheduling, simulation stepping (WASM, cheap), rendering |
| Analysis worker | decode, beat and structure analysis, fingerprint, alignment |
| Generator worker | generation and verification |

Workers exchange artifacts as canonical JSON bytes (01 sec 6). The main thread never blocks on analysis.

## 2. Audio clock and playback

Playback uses the PCM that our own decoder produced (`SourcePcm`, 05 sec 2.1), so playback and analysis share one sample timeline. For Opus and other formats that go through the browser fallback, playback uses that same fallback decode.

- PCM is handed to Web Audio in 20-second `AudioBuffer` chunks created on demand, scheduled back to back with sample-accurate `start(when, offset)` calls. This avoids holding a second full copy of a long song in memory.
- When playback starts, the app records `ctx_start` (the `AudioContext` time scheduled for song sample `s0`). Then `ctx_position(t) = s0/rate + (t − ctx_start)`, in microseconds of song time.
- Pause stops the sources and remembers the song position; resume schedules from it.
- `HTMLMediaElement` is not used for gameplay audio, because its `currentTime` is not sample-accurate and it would decode the file a second time.

## 3. Game loop

Every animation frame:

```
now_heard   = song_time_heard(performance.now())                       // 12 sec 1
target_tick = floor(now_heard · 240 / 10⁶)
apply queued inputs (sec 3.1)
while sim.tick < target_tick and steps < 60: sim.step(input_at(sim.tick)); steps += 1
if sim.tick < target_tick: resync (sec 3.2)
render(state at floor((now_heard + visual_offset_us) · 240 / 10⁶))     // 12 sec 5
```

The physics runs at a fixed 240 ticks per second of song time, whatever the display rate. At 60 Hz that is 4 steps per frame. Rendering may interpolate positions between ticks for smoothness; interpolation is visual only.

### 3.1 Input and rollback

Each input event is converted to a corrected song time (12 sec 1) and then to `(tick, sub_tick_us, buttons)`. Because of input latency, an event can arrive for a tick the simulation has already passed. The runtime keeps a snapshot of the simulation state for each of the last 60 ticks (250 ms). When an event lands on an earlier tick, the runtime restores that snapshot and re-simulates to the present with the event in place. Typical input latency (under 50 ms) means at most about 12 ticks of re-simulation, which costs microseconds. Events older than 250 ms are applied at the oldest kept tick and flagged in the replay.

This keeps the rule that a press acts at the moment the player heard, and makes replays exact: the replay stores the same `(tick, sub_tick_us, buttons)` triples the simulation consumed (12 sec 7).

### 3.2 Resync

If the simulation falls more than 60 ticks behind (a stalled tab, a slow device), the runtime pauses audio, catches up the simulation without rendering, and resumes. If the page is hidden, the game pauses.

## 4. Death and respawn

1. On `dead`, the screen fades for 300 ms and audio fades out.
2. The respawn point is the last checkpoint the player passed (x ≥ checkpoint x while grounded), or the spawn.
3. Audio seeks to one bar before the checkpoint's `sample` (bar length from the structure) and plays that bar as a count-in while the player is shown standing at the checkpoint, controls locked.
4. At the checkpoint tick, control returns. If right is held, the player starts at `vx = run_speed`, so they rejoin the golden path exactly in step with the music.
5. Judgments for actions after the checkpoint are cleared and re-earned (12 sec 4).

## 5. End of song

Per `GenParams.end_policy` (10 sec 4.3): with `loop_last_phrase`, the audio loops the last phrase, crossfading 50 ms at the seam, until the player reaches the goal. The goal plays the tileset's `goal` sound and shows the `ScoreReport`.

## 6. Sharing a level

### 6.1 What a share contains

A share is a `.mpshare` file: gzip-compressed canonical JSON matching `schemas/level-share.schema.json`. It contains the `BeatArtifact`, `StructureArtifact`, optional `AnalysisOverride`, a fingerprint excerpt with its onset excerpt (07 sec 4), `GenParams`, the tileset's physics spec, tile rules and ids (plus an optional `https://` URL for the tileset), `gen_version` and `expected_level_key`. It never contains audio. Optional `song_hint` (artist, title, duration) helps the recipient pick the right file.

Expected size for a 4-minute song: about 100–250 KB of JSON before gzip, most of it the fingerprint excerpt (≈ 56 KB raw, 07 sec 4); landmark hashes compress poorly, so expect roughly 80–150 KB after **[design estimate]**. Shares travel as files (any messenger, email, a link to a file host). No server is involved.

### 6.2 Import

```
import_share(share_bytes, recipient_audio_file):
  share  = parse + validate(share_bytes)                     // unknown fields: info; field errors: warning
  pcm    = decode(recipient_audio_file)                       // 05 sec 2
  fp     = fingerprint(pcm)                                    // 07
  m      = match(query = fp, candidate = share.fingerprint_excerpt)   // 07 sec 6–7
  if m.matched and |m.speed_ppm| ≤ 500:
     map = s_bundle = s_recipient + m.offset_samples                    // samples at 22 050 Hz
  elif m.matched:
     warn SHARE_SPEED_MISMATCH                                          // different master or tempo-changed copy
     map = recording alignment, s_bundle = a·s_recipient + c (07 sec 6.2, 08 sec 3)
  else:
     warn SHARE_NO_MATCH; offer: play anyway with map = identity, or analyze this file as a new song
  level = generate(share.beats, share.structure, share.override,
                   normalize(share.tileset.physics), share.tileset.rules, share.params)
  if level.level_key != share.expected_level_key: warn SHARE_KEY_MISMATCH   // e.g. different gen_version
  play(level, pcm, timeline_map = map)
```

The offset and speed live only in the playback timeline map and the shared artifacts stay untouched, so the level and its `level_key` stay identical to the sharer's. Every problem is a warning; the recipient can always play.

### 6.3 Export

`export_share(level)` writes the artifacts the level was built from, plus the fingerprint excerpt of the sharer's file and `expected_level_key`. Replays and scores can be attached as `extras` (unknown fields are allowed).

## 7. Storage

Everything is local, in the Origin Private File System or IndexedDB:

| Store | Key |
|---|---|
| Analysis bundles | `analysis_key` |
| Levels and verify reports | `level_key` |
| Tilesets | `package_sha256` |
| Replays, best scores | `level_key` |
| Calibration | device |
| Song files | only if the player opts in; otherwise a File System Access handle where the browser supports it, else the player re-picks the file |

## 8. Offline and privacy

The app is a PWA: a service worker caches the app shell and the default tileset. All analysis and generation run on the device. The only network requests are the ones the player starts (fetching a tileset or share by URL, opening a community index). No telemetry by default.

## 9. Controls

| Device | Mapping |
|---|---|
| Keyboard | left/right: arrows or A/D; jump: Space, Z, W or Up |
| Gamepad | d-pad or left stick; jump: A (south button) |
| Touch | left and right zones plus a jump button; or **one-button mode**, where the game holds right and the screen is one jump button, with a brake zone at the left edge |

One-button mode fits the runner model (10 sec 2.1): holding right is the golden path, so a phone player only times jumps.

## 10. Tests

RT-01..08 and SHARE-01..06 in 15.
