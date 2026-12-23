// Runs the determinism check inside wasm32 (wasm-bindgen, Node target) and prints the same lines
// as `mpe-cli determinism-check`. Usage:
//   node tools/wasm/determinism-node.mjs <pkg dir from wasm-bindgen --target nodejs> <corpus manifest>
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';

const [pkgDir, manifestPath] = process.argv.slice(2);
if (!pkgDir || !manifestPath) {
  console.error('usage: determinism-node.mjs <pkg dir> <manifest>');
  process.exit(2);
}
const require = createRequire(import.meta.url);
const wasm = require(resolve(pkgDir, 'mpe_wasm.js'));
const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
const base = dirname(manifestPath);
const fixtures = [];
const audio = [];
const tilesets = [];
for (const item of manifest.items) {
  if (item.kind === 'fixture') {
    // Pass the raw text through so JS never reparses numbers.
    fixtures.push(`[${JSON.stringify(item.id)},${readFileSync(join(base, item.path), 'utf8')}]`);
  } else if (item.kind === 'audio') {
    const bytes = readFileSync(join(base, item.path));
    const got = createHash('sha256').update(bytes).digest('hex');
    if (item.sha256 && got !== item.sha256) throw new Error(`${item.path}: sha256 ${got}, manifest says ${item.sha256}`);
    audio.push([item.id, bytes]);
  } else if (item.kind === 'tileset') {
    const bytes = readFileSync(join(base, item.path));
    const got = createHash('sha256').update(bytes).digest('hex');
    if (item.sha256 && got !== item.sha256) throw new Error(`${item.path}: sha256 ${got}, manifest says ${item.sha256}`);
    tilesets.push([item.id, bytes]);
  } else {
    throw new Error(`unsupported kind ${item.kind}`);
  }
}
process.stdout.write(wasm.determinism_lines(`[${fixtures.join(',')}]`) + '\n');
for (const [id, bytes] of audio) {
  process.stdout.write(wasm.audio_lines(id, bytes) + '\n');
}
for (const [id, bytes] of tilesets) {
  process.stdout.write(wasm.tileset_lines(`[${fixtures.join(',')}]`, id, bytes) + '\n');
}

const vectorFails = JSON.parse(wasm.check_detcore_vectors(readFileSync('spec/vectors/detcore.json', 'utf8')));
if (vectorFails.length) {
  console.error('detcore vector failures in wasm:', vectorFails);
  process.exit(1);
}
console.error('wasm: detcore vectors pass');

if (process.env.MPE_BENCH) {
  const n = 20_000_000;
  const t0 = performance.now();
  wasm.bench_physics(n);
  const s = (performance.now() - t0) / 1000;
  console.error(`wasm physics: ${(n / s / 1e6).toFixed(1)} M ticks/s (target >= 5)`);
}
