# 17. Open questions, unverified facts and later work

This file collects everything in the spec that is a guess, could not be checked, or was deliberately left for later. Coding agents should treat each item as a known gap: build around it, and update this file when an item is settled.

## 1. Facts not verified during research

| Item | Where it matters | How to settle |
|---|---|---|
| Symphonia builds for `wasm32` and decodes every listed codec there | 05 sec 2.1, whole web plan | M0 spike: build `mpe-wasm` with each codec and run ING-01 |
| Beat This front-end parameters (sample rate, hop, mel settings) and exact architecture | 05 sec 7 | Read the official repository's inference code; BEAT-12 parity |
| Neural tier speed on phones | 05 sec 7, 14 sec 5.1 | BEAT-13 on the reference phones |
| Browser support for `AudioContext.outputLatency` and `getOutputTimestamp` across Chromium, Firefox and Safari, desktop and mobile | 12 sec 1 | Test page in M5; the tap test covers gaps either way |
| Whether patents cover landmark fingerprinting or related methods in any market | 07 sec 9 | Legal check before any commercial release |
| Chromaprint's license | not used; recorded because it was considered | Only matters if adopted later |
| `libm` crate and `mir_eval` licenses | 16 | Re-check at release |
| Davies, Degara and Plumbley 2009 tech report and the PCG tech report are not in OpenAlex | 14 sec 3, 04 sec 4 | Cited from their publishers' pages; the PCG test vector matches the official demo |
| Share file size (80–150 KB compressed) | 13 sec 6.1 | Measure in SHARE-06 |

## 2. Design guesses to tune with data

Every **[design]** number in the spec is a starting point. The ones most likely to move:

- Difficulty table: windows, action rates, hold tolerances, verb weights (10 sec 3.1, 3.5).
- Judgment windows 35/70/120 ms and points (12 sec 3). Tune with playtest replays (14 sec 6).
- Salience weights 500/350/150 and the intensity scaling of the action rate (10 sec 3.3).
- Fingerprint acceptance thresholds (07 sec 6.1) and the version-match threshold 0.25 (07 sec 8.3).
- Alignment gap costs and acceptance thresholds (08 sec 4.3, 4.6).
- Structure weights (novelty 0.7, stripe 0.3; label threshold 0.78) (06).
- Accuracy and timing targets (14 sec 5).

## 3. Speculative ideas in the spec

- Offset refinement reaching about ±1 ms from onset envelopes alone (07 sec 6.3). FP-05 decides.
- Section function guesses (chorus, verse, intro) from repetition and intensity (06 sec 5.3). Used only for UI text and optional zone art.
- Air-jump solving and its difficulty weights (10 sec 5.6).
- Practice speed with pitch kept (12 sec 6) needs a time-stretch; v1 may ship with pitch drop only.
- Structure accuracy on real pop songs (14 sec 5.3).
- Whether levels *feel* musical: no automated test can show it. Human playtests (14 sec 6) are the only check.

## 4. Questions for Ashton

These are product choices the spec does not make:

1. **Repository name and hosting.** The spec assumes a new standalone repo with no shared code, but no repo exists yet.
2. **Community tileset index.** Where the first index lives (11 sec 10), and whether Ashton curates it.
3. **Default tileset art.** Who makes the CC0 default art (11 sec 11).
4. **Neural tier as default.** Keep classic as default until phones meet BEAT-13, or make neural the default on desktop now.
5. **Live-version transfer.** Offered automatically when a version match is found, or only on request (10 sec 7).
6. **Deaths and grades.** The spec keeps S grade for deathless runs and charges no other penalty (12 sec 4).

## 5. Later work (out of scope for v1)

- Rhythm hazards that toggle on beats (`GenParams.rhythm_hazards`, reserved; 10 sec 12).
- Learned version-identification embeddings for large libraries [lit: yesiler2020] (07 sec 8).
- Native desktop and mobile builds beyond the PWA; the Rust core already supports native targets.
- A level editor that starts from a generated level.
- Online leaderboards (would need a server and replay verification, which 12 sec 7 already makes possible).
- MIDI input (excluded by Ashton's decision: audio files only).
