// Neural-tier speed in wasm (BEAT-13 estimate): node tools/wasm/nn-bench.mjs target/wasm-node [seconds]
import { createRequire } from "node:module";
import path from "node:path";
const require = createRequire(import.meta.url);
const dir = path.resolve(process.argv[2] ?? "target/wasm-node");
const seconds = Number(process.argv[3] ?? 30);
const w = require(path.join(dir, "mpe_wasm.js"));
const frames = Math.round(seconds * 50);
const t0 = performance.now();
const n = w.nn_bench(frames);
const s = (performance.now() - t0) / 1000;
console.log(`wasm: ${n} frames (${seconds} s of audio) in ${s.toFixed(2)} s; about ${(s * 240 / seconds).toFixed(0)} s for a 4-minute song`);
