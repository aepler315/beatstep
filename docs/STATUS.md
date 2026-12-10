# Build status

| Milestone | State | Acceptance tests passing | Not yet |
|---|---|---|---|
| M4 tilesets and skinning | built | TS-01..08, TS-10 (hash check part); TS-09: 1 CPU hour of PNG and package fuzzing, 19.07 million PNG cases and 1.54 million package cases, 0 panics, slowest case 0.11 s, peak memory 25 MiB; GEN-02 (different art, same level); native and wasm skin identical; default tileset Meadow (CC0) | TS-10 fetching by URL and the cache come with the runtime (M5). Tileset index (17 sec 4 q2) not built. Air jumps and one-way platforms are still not generated, so the plank tile is unused in generated levels |
| M3 level generator | built | GEN-01, 03..09, 11, 12 (GEN-12: a 10-minute song at d5 in about 0.45 s); 10 020-level sweep verified and softlock-free (GEN-05, 06); native and wasm levels identical; the free-play level part of BEAT-09 | Fallback rate 20 % of sections against 2 % (11 % at d1, 18 % d2, 16 % d3, 15 % d4, 43 % d5 in the 2 400-level sweep; SPEC-NOTES 34, 34k). GEN-10 live-version transfer needs alignment and the tier 2.4 corpus. Air jumps, one-way platforms and skin not generated yet. GEN-02 is tested with M4 |
| M1 ingest, beats, tempo, meter | built | ING-01 (every format, native and wasm identical), ING-02..08 (ING-08: 1 CPU hour after one hang fix, 145 412 cases, no panic, hang or memory blow-up), BEAT-01, 02, 03, 05, 06, 07, 09 (the free-play level part of BEAT-09 comes with M3) | BEAT-04: the 70 BPM kit track with eighth-note hats reads as 140. BEAT-08: 7/8 click downbeats F 0.56 (meter right on every track). Also 4 of 37 tracks read 4/4 as 2/4, and const_128's downbeats land on beat 2 or 4. BEAT-10..13 need the real-music corpus and the neural tier |
| M2 physics, jump tables, reachability | built | PHY-01..10 (PHY-10: 1000/1000 traces identical to the Python reference); 32.9 M ticks/s native, 15.8 M in wasm (targets 20 and 5) | miri runs in CI on PHY-01, 03, 08 (clean locally); the full suite is too slow under miri |
| M0 core, schemas, determinism harness | built | CORE-01..06, DET-01..03, DET-06 (core part), DET-07, DET-08 static guards | DET-04 full corpus (needs audio, M1+), real-browser runs (M5), miri on PHY/GEN/SCO (with those crates) |

Default choices for open product questions (spec 17 sec 4) are listed here as each milestone uses one.

- **Neural tier as default (17 sec 4 q4):** classic is the default; the neural tier is not built yet, and asking for it falls back to classic with `BEAT_NN_UNAVAILABLE`.
- **Default tileset art (17 sec 4 q3):** original CC0 art drawn by code (`tools/make_default_tileset.py`), so it can be changed or replaced without any licensing question.
