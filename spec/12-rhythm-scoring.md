# 12. Rhythm scoring, latency and replays

Crate: `mpe-score` (pure functions over a level and a replay) plus input and audio-clock code in `/web`.

The rhythm rule Ashton set: on-beat inputs clear everything, off-beat play still works but scores lower. The geometry delivers the first half (10 sec 6). This file delivers the second half: a score that rewards timing without ever blocking progress.

## 1. Timeline and corrected input times

All judgment happens on **song time**: the position in the song, in microseconds, of the sound the player hears.

```
song_time_heard(now) = ctx_position(now) − output_latency − audio_offset_us
song_time(press)     = ctx_position(press_event_time − input_offset_us) − output_latency − audio_offset_us
```

- `ctx_position` maps an `AudioContext` time to song microseconds, using the start time recorded when playback was scheduled (13 sec 2).
- Event timestamps (`KeyboardEvent.timeStamp`, `PointerEvent.timeStamp`) are in the `performance.now()` clock. They are mapped to `AudioContext` time with the pairs that `AudioContext.getOutputTimestamp()` returns, refreshed every frame.
- `output_latency` is `AudioContext.outputLatency` where the browser provides it, otherwise `baseLatency`, otherwise 0. Browser support for `outputLatency` and `getOutputTimestamp` varies and was not verified for every browser in this spec (17); the tap test (sec 5) absorbs whatever the platform does not report.
- Gamepads are polled once per animation frame; a button change gets the frame's timestamp, so gamepad timing is only frame-accurate (about ±8 ms at 60 Hz).

The physics applies a press at tick `floor(song_time(press) · 240 / 10⁶)` (13 sec 3), so what the player hears, what the physics does and what the score judges share one clock.

## 2. Which action a press belongs to

A jump is attributed **by place**: each judged action owns its takeoff platform (the standing segment the golden path leaves from). The first press that makes the player leave that platform by jumping, while the player is on it or within coyote time after walking off it, is that action's press. An early press that the jump buffer carries into the takeoff (10 sec 6.2) counts with its own press time.

Attribution by place means a player who stopped, fell behind or respawned is still judged on the right obstacle.

## 3. Judging against the grid

The press is judged against the **nearest grid time** of the section's action grid (beats, half beats or quarter beats, 10 sec 3.1), on either side; that grid time may differ from the action's own golden beat. A player who arrives a beat late and jumps on the next beat is on the beat, and scores as such.

```
error_us = song_time(press) − nearest grid time (in µs, via sample_to_us)
```

Grades by `|error_us|` [design]:

| Grade | Window | Points |
|---|---|---|
| perfect | ≤ 35 ms | 300 |
| great | ≤ 70 ms | 200 |
| good | ≤ 120 ms | 100 |
| off | larger | 25 (the jump still worked) |
| missed | the action's platform was left without a jump (fell, died, or walked off onto a lower route) | 0 |

Actions of kind `drop`, and all actions in free-play zones, are not judged. Air jumps are judged like jumps; their platform is the jump they extend.

## 4. Score

```
combo        = consecutive perfect, great or good; off or missed resets it to 0
mult_permille = 1000 + 25 · min(combo_before_this_action, 40)                (1.0× to 2.0×)
score       += round_div(points · mult_permille, 1000)
pace_permille = share of judged actions whose press lies within the action's own golden window
                [tick − window_early_ticks, tick + window_late_ticks]
pace_bonus    = round_div(Σ points · pace_permille, 10 000)                   (up to +10 %)
accuracy_permille = round_div(1000 · Σ points, 300 · judged_actions)
```

Letter grade from `accuracy_permille`: S ≥ 950 with no missed actions and no deaths; A ≥ 900; B ≥ 800; C ≥ 650; otherwise D. `cleared` is true when the player touched the goal.

**Deaths and retries.** After a respawn (13 sec 4), the actions inside the replayed span are judged again and the new judgment replaces the old one. Deaths are counted and shown; they cost no points beyond the replaced judgments, which keeps practice friendly.

All arithmetic is integer, so the same replay gives the same score on every device (SCO-04).

## 5. Latency calibration

`Calibration` (`schemas/calibration.schema.json`) holds `audio_offset_us`, `visual_offset_us` and `input_offset_us`, stored per device.

**Audio tap test.** Play a click track at 100 BPM for 16 clicks. The player taps along. Discard the first 4 taps, then taps more than 150 ms from the running median. `audio_offset_us` = median of `(tap time − click time)` over the rest, measured with offsets set to 0. At least 8 taps must remain, otherwise the test asks to try again.

**Visual tap test.** Same, with a flashing square and no sound. `visual_offset_us` = the median.

The tests measure input latency mixed into both numbers and cannot separate it, so `input_offset_us` stays 0 unless the player sets it by hand (`method: manual`). The default (`method: default`) is all zeros plus the browser's reported latency.

**Rendering.** The renderer draws the simulation state for song time `song_time_heard(now) + visual_offset_us`, which makes a frame show the moment the player will be hearing when the frame reaches the screen.

## 6. Assist options

All are off by default and flagged in the score report (`assist: true`); none changes the level.

- **Practice speed** 50–100 %. Audio plays slower and the game's tick clock follows song time, so everything slows together and the level stays valid. A plain `AudioBufferSourceNode.playbackRate` also lowers the pitch; keeping pitch needs a time-stretch, which is **[speculative]** for v1.
- **Beat cue:** a flash and optional click on every grid time.
- **Auto-jump:** the game presses jump at golden ticks; the player only steers.
- **Wider judgment:** all grade windows × 1.5.

## 7. Replays

`Replay` (`schemas/replay.schema.json`): `level_key`, `calibration`, `engine_version`, `start_tick`, and `events` as `[tick, sub_tick_us, buttons]` sorted by time, where `buttons` bits are `1` left, `2` right, `4` jump and `sub_tick_us ∈ [0, 4166]` is the corrected press time inside the tick.

Corrected song times are stored, so a replay re-simulates identically on any device whatever its latency. The replay checker rebuilds the level from `level_key` inputs, runs the physics with the events and recomputes the `ScoreReport`. A replay whose recomputed score differs from a claimed score is simply shown with the recomputed one.

Size: about 8 bytes per event after LEB128 delta coding; a 4-minute song with 600 events is under 5 KB.

## 8. Tests

SCO-01..10 in 15.
