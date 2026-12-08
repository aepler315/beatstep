// Neural-tier speed in wasm (BEAT-13 estimate): node tools/wasm/nn-bench.mjs target/wasm-node [seconds]
// The network runs on chunks of up to 1500 frames (30 s), and its attention is quadratic in
// chunk length, so a shorter input would understate the cost. The bench runs at least 30 s, so
// every chunk is full length, and scales by the number of chunks `predict` runs
// (crates/mpe-beat/src/nn/model.rs), not by length.
import { createRequire } from "node:module";
import path from "node:path";
const require = createRequire(import.meta.url);
const dir = path.resolve(process.argv[2] ?? "target/wasm-node");
const FPS = 50;
const CHUNK = 1500;
const BORDER = 6;
// chunks `predict` runs for n frames: starts from -BORDER in steps of CHUNK - 2·BORDER
const chunks = (n) => (n <= 0 ? 0 : Math.ceil(n / (CHUNK - 2 * BORDER)));
const seconds = Math.max(CHUNK / FPS, Number(process.argv[3] ?? CHUNK / FPS));
const frames = Math.round(seconds * FPS);
const w = require(path.join(dir, "mpe_wasm.js"));
const t0 = performance.now();
const n = w.nn_bench(frames);
const s = (performance.now() - t0) / 1000;
const song = chunks(240 * FPS);
console.log(
  `wasm: ${n} frames (${seconds} s of audio, ${chunks(frames)} chunks) in ${s.toFixed(2)} s; ` +
    `about ${((s * song) / chunks(frames)).toFixed(0)} s for a 4-minute song (${song} chunks)`,
);
