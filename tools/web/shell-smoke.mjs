// End-to-end smoke test of the browser shell's engine calls, in Node (no audio device, no
// canvas): decode a song, find beats, build the stand-in structure, generate with the default
// tileset, skin it, then play it with the shell's frame loop against a simulated audio clock
// (auto-jump assist, right held) until the goal. Run after tools/web/build.sh:
//   node tools/web/shell-smoke.mjs corpus/gen/det_kit_48k.wav
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import init, { Track, generate_level, TilesetView, Game, tileset_check } from '../../web/pkg/mpe_wasm.js';
import { planSegments, usToFrame } from '../../web/src/chunks.js';
import { warpAudio } from '../../web/src/timemap.js';

const songPath = process.argv[2] || 'corpus/gen/det_kit_48k.wav';
await init({ module_or_path: readFileSync('web/pkg/mpe_wasm_bg.wasm') });

const t0 = performance.now();
const track = new Track(readFileSync(songPath), songPath);
const beats = track.beats_json();
const nBeats = JSON.parse(beats).beats.length;
console.log(`decoded ${songPath}: ${track.rate()} Hz, ${track.channels()} ch, ${track.frames()} frames, ${nBeats} beats (${Math.round(performance.now() - t0)} ms)`);
assert.ok(nBeats > 16);
const ch0 = track.channel(0, 0, 1000);
assert.equal(ch0.length, 1000);

const ts = new Uint8Array(readFileSync('web/assets/default.mptiles'));
assert.equal(JSON.parse(tileset_check(ts, '')).ok, true);
const tampered = ts.slice();
tampered[tampered.length - 30] ^= 0xff;
const tc = JSON.parse(tileset_check(tampered, JSON.parse(tileset_check(ts, '')).package_sha256));
assert.equal(tc.ok, false, 'a tampered package with an index hash is not used (TS-10)');

const structure = track.structure_json();
const out = JSON.parse(generate_level(beats, structure, ts, 2, 0));
assert.ok(out.level, JSON.stringify(out.diagnostics));
assert.equal(out.report.passed, true);
const view = new TilesetView(ts);
const skin = JSON.parse(view.skin(JSON.stringify(out.level)));
assert.ok(skin.skin, 'skinned');
const info = JSON.parse(view.info());
assert.ok(info.atlases.length > 0 && view.atlas_rgba(0).length === info.atlases[0][0] * info.atlases[0][1] * 4);
console.log(`level: ${out.level.actions.length} actions, verified; skin ${skin.skin.width}x${skin.skin.height}, tileset ${info.name}`);

// Play: the same calls main.js makes, with a 60 Hz display and the audio clock at 0.
const game = new Game(JSON.stringify(out.level), beats, JSON.stringify(out.physics), JSON.stringify({ auto_jump: true }), 20_000);
const endUs = Math.floor((track.frames() * 1e6) / track.rate());
const loopOk = game.set_loop(Math.max(0, endUs - 8_000_000), endUs);
let ctxUs = 0;
game.start(ctxUs + 150_000, game.start_song_us());
game.input(game.heard_us(ctxUs), 2);
let frames = 0;
let deaths = 0;
let planned = usToFrame(game.start_song_us(), track.rate());
while (!game.done() && frames < 60 * 900) {
  ctxUs = Math.round((frames * 1e6) / 60);
  if (game.playing()) {
    const r = game.frame(ctxUs);
    if (r[1]) {
      const s = game.pause(ctxUs);
      game.catch_up();
      game.start(ctxUs + 50_000, s);
    }
    if (r[2]) {
      deaths++;
      game.pause(ctxUs);
    }
  } else if (game.waiting_for_respawn()) {
    game.respawn(ctxUs + 300_000);
  }
  // What the audio scheduler would plan for the next 1.5 s.
  const until = usToFrame(game.song_us(ctxUs) + 1_500_000, track.rate());
  if (until > planned) {
    const segs = planSegments({ rate: track.rate(), totalFrames: track.frames(), loop: loopOk ? { startFrame: usToFrame(endUs - 8_000_000, track.rate()), endFrame: track.frames() } : null, from: planned, until });
    for (const s of segs) assert.ok(s.frames > 0 && s.audioFrame + s.frames <= track.frames());
    planned = until;
  }
  frames++;
}
const rep = JSON.parse(game.report());
console.log(`played ${frames} frames: cleared ${rep.cleared}, grade ${rep.grade}, deaths ${deaths}, judged ${rep.judgments.length}`);
assert.equal(rep.cleared, true);
assert.equal(deaths, 0);
assert.equal(rep.assist, true);
assert.ok(JSON.parse(game.replay()).events.length >= 1);
// level share (13 sec 6): export from this track, import against the same file
const share = track.share_export(JSON.stringify(out.level), ts, '', 2, 0, 'smoke');
assert.ok(share.length > 100 && share[0] === 0x1f && share[1] === 0x8b, 'gzip share');
const imp = JSON.parse(track.share_import(share));
assert.ok(imp.level, JSON.stringify(imp.diagnostics));
assert.equal(imp.level.level_key, out.level.level_key, 'the share rebuilds the same level');
assert.equal(imp.map.kind, 'offset');
console.log(`share: ${share.length} bytes, imported level key matches, offset ${imp.map.offset_samples} samples`);
// A copy played 2 % fast: import maps it (SHARE-03) and warpAudio puts it back on the shared
// timeline, sample for sample within interpolation error.
const rate = track.rate();
const orig = track.channel(0, 0, track.frames());
const speed = 1.02;
const fast = new Float32Array(Math.floor(orig.length / speed));
for (let i = 0; i < fast.length; i++) {
  const p = i * speed;
  const j = Math.floor(p);
  fast[i] = j + 1 < orig.length ? orig[j] * (1 - (p - j)) + orig[j + 1] * (p - j) : orig[j];
}
const fastTrack = new Track(wav16(fast, rate), 'fast.wav');
const impFast = JSON.parse(fastTrack.share_import(share));
assert.ok(impFast.level, JSON.stringify(impFast.diagnostics));
assert.ok(['linear', 'anchors'].includes(impFast.map.kind), impFast.map.kind);
assert.ok(impFast.diagnostics.some((d) => d.code === 'SHARE_SPEED_MISMATCH'));
const song = { rate, frames: fast.length, pcm: [fast] };
warpAudio(song, impFast.map);
// compare 20 ms RMS envelopes of the warped copy and the original
const env = (x) => {
  const w = Math.round(rate / 50);
  const out = [];
  for (let i = 0; i + w <= x.length; i += w) {
    let e = 0;
    for (let k = i; k < i + w; k++) e += x[k] * x[k];
    out.push(Math.sqrt(e / w));
  }
  return out;
};
const ea = env(orig);
const eb = env(song.pcm[0]);
const m = Math.min(ea.length, eb.length) - 5;
let num = 0;
let da = 0;
let db = 0;
for (let i = 5; i < m; i++) {
  num += ea[i] * eb[i];
  da += ea[i] * ea[i];
  db += eb[i] * eb[i];
}
const corr = num / Math.sqrt(da * db);
console.log(`share at ${speed}x: map ${impFast.map.kind}, a ${impFast.map.a.toFixed(5)}, warped length ${song.frames} of ${orig.length}, envelope correlation ${corr.toFixed(4)}`);
assert.ok(Math.abs(song.frames - orig.length) < rate * 0.05, 'warped length');
assert.ok(corr > 0.98, 'warped audio lines up');

function wav16(x, sr) {
  const b = Buffer.alloc(44 + x.length * 2);
  b.write('RIFF', 0);
  b.writeUInt32LE(36 + x.length * 2, 4);
  b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(sr, 24);
  b.writeUInt32LE(sr * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write('data', 36);
  b.writeUInt32LE(x.length * 2, 40);
  for (let i = 0; i < x.length; i++) b.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(x[i] * 32767))), 44 + i * 2);
  return new Uint8Array(b);
}
console.log('shell smoke test passed');
