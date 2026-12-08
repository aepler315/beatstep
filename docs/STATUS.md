# Build status

| Milestone | State | Acceptance tests passing | Not yet |
|---|---|---|---|
| M2 physics, jump tables, reachability | built | PHY-01..10 (PHY-10: 1000/1000 traces identical to the Python reference); 32.9 M ticks/s native, 15.8 M in wasm (targets 20 and 5) | miri runs in CI on PHY-01, 03, 08 (clean locally); the full suite is too slow under miri |
| M0 core, schemas, determinism harness | built | CORE-01..06, DET-01..03, DET-06 (core part), DET-07, DET-08 static guards | DET-04 full corpus (needs audio, M1+), real-browser runs (M5), miri on PHY/GEN/SCO (with those crates) |

Default choices for open product questions (spec 17 sec 4) are listed here as each milestone uses one.
