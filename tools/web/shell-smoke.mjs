// End-to-end smoke test of the browser shell's engine calls, in Node (no audio device, no
// canvas): decode a song, find beats, build the stand-in structure, generate with the default
// tileset, skin it, then play it with the shell's frame loop against a simulated audio clock
// (auto-jump assist, right held) until the goal. Run after tools/web/build.sh:
//   node tools/web/shell-smoke.mjs corpus/gen/det_kit_48k.wav
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import init, { Track, generate_level, TilesetView, Game, tileset_check } from '../../web/pkg/mpe_wasm.js';
import { planSegments, usToFrame } from '../../web/src/chunks.js';
import { applyInput, stepFrame, wantsBrowserDecode } from '../../web/src/frame.js';
import { warpAudio } from '../../web/src/timemap.js';
import { Controls, RIGHT } from '../../web/src/input.js';
import { accept, cacheKey } from '../../web/src/tilesets.js';
import { gridCells } from '../../web/src/render.js';
import { ctxUsAt } from '../../web/src/audio.js';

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
// The cache is read with an index hash (with or without its prefix) and written with the
// package_sha256 that tileset_check returns: both give the same key.
const pkgSha = JSON.parse(tileset_check(ts, '')).package_sha256;
assert.ok(pkgSha.startsWith('sha256:'));
assert.equal(cacheKey(pkgSha.slice('sha256:'.length)), cacheKey(pkgSha));
assert.equal(cacheKey(pkgSha), pkgSha);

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

// Play: the same calls main.js makes, with a 60 Hz display and the audio clock at 0, in
// one-button mode (right held from the first tick, 13 sec 9).
const game = new Game(JSON.stringify(out.level), beats, JSON.stringify(out.physics), JSON.stringify({ auto_jump: true }), 20_000);
const endUs = Math.floor((track.frames() * 1e6) / track.rate());
const loopOk = game.set_loop(Math.max(0, endUs - 8_000_000), endUs);
let ctxUs = 0;
game.start(ctxUs + 150_000, game.start_song_us());
const held = new Controls(() => {}, { oneButton: true }).held();
assert.equal(held, RIGHT, 'one-button mode holds right before any input');
game.input(game.start_song_us(), held);
let frames = 0;
let deaths = 0;
let planned = usToFrame(game.start_song_us(), track.rate());
while (!game.done() && frames < 60 * 900) {
  ctxUs = Math.round((frames * 1e6) / 60);
  if (game.playing()) {
    const r = stepFrame(game, ctxUs, { stop() {}, resume: (s) => game.start(ctxUs + 50_000, s) });
    if (r[2]) {
      deaths++;
      game.pause(ctxUs);
    }
  } else if (game.waiting_for_respawn()) {
    game.respawn(ctxUs + 300_000);
  }
  // What main.js draws (12 sec 5): offset 0 is the simulation state itself; a negative offset
  // reads a kept snapshot behind it, a positive one a prediction ahead (visual only).
  const body = game.body();
  assert.deepEqual(game.visual_body(ctxUs, 0), body, `frame ${frames}: offset 0 draws the state`);
  const behind = game.visual_body(ctxUs, -50_000)[6];
  const ahead = game.visual_body(ctxUs, 50_000)[6];
  assert.ok(behind <= body[6] && body[6] - behind <= 12, `frame ${frames}: ${behind} behind ${body[6]}`);
  assert.ok(ahead >= body[6] && ahead - body[6] <= 12, `frame ${frames}: ${ahead} ahead of ${body[6]}`);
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
assert.equal(JSON.parse(game.replay()).late_events, undefined, 'the held state is not a late event');
if (loopOk) assert.deepEqual(JSON.parse(game.replay()).loop, { loop_start_us: Math.max(0, endUs - 8_000_000), end_us: endUs }, 'the replay carries the loop');

// The beat cue's grid (12 sec 6): each section's judging grid, from the level's own actions up.
{
  let finer = 0;
  for (let d = 1; d <= 5; d++) {
    const lv = JSON.parse(generate_level(beats, structure, ts, d, 0));
    if (!lv.level) continue;
    const g = new Game(JSON.stringify(lv.level), beats, JSON.stringify(lv.physics), '{}', 20_000);
    for (const a of lv.level.actions) {
      if (a.subdivision) assert.ok(g.grid_div(a.section) >= a.subdivision, `difficulty ${d} section ${a.section}`);
    }
    for (let sec = 0; sec < lv.level.zones.length; sec++) {
      assert.ok([1, 2, 4].includes(g.grid_div(sec)));
      if (g.grid_div(sec) > 1) finer++;
    }
    assert.equal(g.grid_div(1_000_000), 1, 'a section past the level has the beat grid');
    g.free();
  }
  assert.ok(finer > 0, 'the harder difficulties judge some section on half beats');
  console.log(`cue grid: ${finer} sections judged on half or quarter beats`);
}

// A stall long enough for a resync, with right held and no jumps: the player dies while the
// simulation catches up. The death goes through the fade and respawn (13 sec 3.2, 4) instead
// of the timeline restarting while the session waits for a respawn forever.
{
  const stallUs = 150_000 + 20_000_000;
  let found = null;
  for (let d = 2; d <= 5 && !found; d++) {
    const lv = JSON.parse(generate_level(beats, structure, ts, d, 0));
    if (!lv.level) continue;
    const g = new Game(JSON.stringify(lv.level), beats, JSON.stringify(lv.physics), '{}', 20_000);
    g.start(150_000, g.start_song_us());
    g.input(g.start_song_us(), RIGHT);
    let resumed = 0;
    const r = stepFrame(g, stallUs, { stop() {}, resume: (s) => (resumed++, g.start(stallUs + 50_000, s)) });
    if (r[2]) found = { d, g, r, resumed };
    else g.free();
  }
  assert.ok(found, 'some difficulty kills a player who never jumps');
  const { d, g, r, resumed } = found;
  assert.ok(r[0] > 60, 'the death came in the catch-up, past the frame step limit');
  assert.equal(resumed, 0, 'the audio is not resumed after a death in the catch-up');
  assert.ok(!g.playing() && g.waiting_for_respawn(), 'paused, waiting for the respawn');
  // main.js: fade, then respawn from the count-in, then play on until the next death.
  let now = stallUs;
  g.pause(now);
  g.respawn(now + 300_000);
  assert.ok(g.playing() && !g.waiting_for_respawn(), 'respawned');
  let steps = 0;
  for (let i = 0; i < 60 * 60 && !g.waiting_for_respawn(); i++) {
    now += 16_667;
    steps += stepFrame(g, now, { stop() {}, resume: (s) => g.start(now + 50_000, s) })[0];
  }
  assert.ok(steps > 0, 'the simulation runs again after the respawn');
  assert.equal(g.body()[8], 2, 'and reaches the next death');
  console.log(`stall at d${d}: died after ${r[0]} catch-up steps, respawned, ran ${steps} steps to the next death`);
}

// A button let go while the page is hidden (game paused) acts where play resumes, so right is
// not left held in the simulation after Resume (13 sec 3.2, main.js).
{
  const g = new Game(JSON.stringify(out.level), beats, JSON.stringify(out.physics), JSON.stringify({ auto_jump: true }), 20_000);
  let now = 0;
  const audio = { stop() {}, resume: (s) => g.start(now + 50_000, s) };
  g.start(150_000, g.start_song_us());
  g.input(g.start_song_us(), RIGHT);
  for (let i = 0; i < 120; i++) stepFrame(g, (now += 16_667), audio);
  assert.ok(g.body()[2] > 0, 'running right');
  g.pause(now); // hidden
  const pausedTick = g.tick();
  applyInput(g, now + 1_000_000, 0);
  now += 3_000_000;
  const s = g.pause(now); // Resume
  g.start(now + 100_000, s);
  for (let i = 0; i < 120; i++) stepFrame(g, (now += 16_667), audio);
  const ev = JSON.parse(g.replay()).events;
  assert.equal(ev.at(-1)[2], 0, 'the release made while paused reached the simulation');
  assert.ok(ev.at(-1)[0] >= pausedTick, 'at the paused position');
  assert.equal(g.body()[2], 0, 'and the player stopped');
  g.free();
  console.log(`release while paused: applied at tick ${ev.at(-1)[0]} (paused at ${pausedTick})`);
}

// Practice speed with output latency (12 sec 1, SPEC-NOTES 57d): main.js builds the Game with
// latency plus audio offset, both context time, and stamps presses with ctxUsAt, which adds
// the latency back on the output-timestamp path. A press made as a song time is heard reads as
// that song time at 50 % as at 100 % speed.
{
  const latS = 0.2;
  const latencyUs = 200_000;
  for (const speed of [500, 1000]) {
    const g = new Game(JSON.stringify(out.level), beats, JSON.stringify(out.physics), JSON.stringify({ speed_permille: speed }), latencyUs + 0);
    const s0 = g.start_song_us();
    g.start(150_000, s0);
    for (const song of [s0, s0 + 1_000_000, s0 + 7_654_321]) {
      // the sample for `song` is at the speakers at perf time 5000 ms
      const ctx = { outputLatency: latS, baseLatency: 0, getOutputTimestamp: () => ({ contextTime: g.ctx_at(song) / 1e6, performanceTime: 5000 }) };
      const heard = g.heard_us(ctxUsAt(ctx, 5000, latencyUs));
      assert.ok(Math.abs(heard - song) <= 1, `${speed}: heard ${heard} for ${song}`);
    }
    g.free();
  }
  console.log('practice speed: presses read as the song time heard at 50 % and 100 %');
}

// The worker (worker.js): a file that does not decode, after one that did, is reported as an
// error, and the next good file still loads (the old track is not freed twice).
{
  const posted = [];
  globalThis.self = { postMessage: (m) => posted.push(m) };
  await import('../../web/src/worker.js');
  let id = 0;
  const analyze = async (bytes) => {
    await globalThis.self.onmessage({ data: { type: 'analyze', bytes: new Uint8Array(bytes).buffer, name: 'song', id: ++id } });
    return posted.at(-1);
  };
  const wav = readFileSync(songPath);
  const a = await analyze(wav);
  assert.equal(a.ok, true, a.error);
  // The decoded audio stays in the worker: the page reads 20 s pieces of it as it plays
  // (13 sec 2, SPEC-NOTES 57l).
  assert.equal(a.pcm, undefined, 'the analysis does not copy the whole song to the page');
  const read = async (from, n, rev = a.rev) => {
    await globalThis.self.onmessage({ data: { type: 'pcm', from, n, rev, id: ++id } });
    return posted.at(-1);
  };
  const piece = await read(1000, 500);
  assert.equal(piece.ok, true, piece.error);
  assert.equal(piece.pcm.length, a.channels);
  assert.deepEqual(piece.pcm[0], track.channel(0, 1000, 500));
  assert.equal((await read(a.frames - 10, 500)).pcm[0].length, 10, 'cut short at the end');
  assert.equal((await read(0, 31 * a.rate)).ok, false, 'a read is at most 30 s');
  assert.equal((await read(-5, 10)).ok, false);
  const junk = new TextEncoder().encode('this is not audio at all, not even close');
  const bad = await analyze(junk);
  assert.equal(bad.ok, false, 'an undecodable file is an error');
  // A file the built-in decoder cannot read comes back with its bytes for the browser to decode,
  // and the browser's audio sent as 'analyze_pcm' loads as a browser-decoded track (ING-05,
  // SPEC-NOTES 57ad). Here the "browser" hands over the WAV's own samples.
  assert.equal(wantsBrowserDecode(bad.error), true, bad.error);
  assert.deepEqual(new Uint8Array(bad.bytes), junk, 'the bytes come back for the browser decoder');
  {
    const n = track.frames();
    const c = track.channels();
    const pcm = new Float32Array(n * c);
    for (let ch = 0; ch < c; ch++) track.channel(ch, 0, n).forEach((v, i) => { pcm[i * c + ch] = v; });
    await globalThis.self.onmessage({ data: { type: 'analyze_pcm', bytes: bad.bytes, name: 'song.opus', rate: track.rate(), channels: c, pcm, id: ++id } });
    const fb = posted.at(-1);
    assert.equal(fb.ok, true, fb.error);
    assert.ok(JSON.parse(fb.diagnostics).some((d) => d.code === 'ING_NONCANONICAL_DECODE'), fb.diagnostics);
    assert.equal(JSON.parse(fb.meta).decode_path, 'browser_fallback', fb.meta);
    assert.equal(JSON.parse(fb.beats).beats.length, nBeats, 'the same audio gives the same beats');
    const out = JSON.parse(generate_level(fb.beats, fb.structure, ts, 2, 0));
    assert.equal(out.report.passed, true, 'a level is still generated');
    console.log('worker: a file the engine cannot read is analysed from the browser-decoded audio');
  }
  for (let i = 0; i < 2; i++) {
    const b = await analyze(wav);
    assert.equal(b.ok, true, `a good file loads after a bad one: ${b.error}`);
    assert.equal(b.beats, a.beats);
    assert.equal((await read(0, 10, b.rev - 1)).ok, false, 'a read planned against an earlier song is refused');
    assert.equal((await read(0, 10, b.rev)).ok, true);
  }
  console.log(`worker: bad file reported (${bad.error}); the next files load`);
}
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
const fastRead = async (from, n) => [fast.slice(from, Math.min(fast.length, from + n))];
const song = { rate, channels: 1, frames0: fast.length, frames: fast.length, read0: fastRead, read: fastRead };
warpAudio(song, impFast.map);
const warped = new Float32Array(song.frames);
for (let f = 0; f < song.frames; f += 20 * rate) warped.set((await song.read(f, Math.min(20 * rate, song.frames - f)))[0], f);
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
const eb = env(warped);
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

// A valid tileset is used even when it cannot be cached (no IndexedDB, over quota): accept
// resolves with the checked package and a cache warning instead of rejecting (tilesets.js).
{
  assert.equal(typeof globalThis.indexedDB, 'undefined', 'Node has no IndexedDB');
  const noDb = await accept(ts);
  assert.equal(noDb.ok, true);
  assert.equal(noDb.package_sha256, pkgSha);
  assert.equal(noDb.bytes, ts);
  assert.match(noDb.cache_warning, /not cached/);
  // Over quota: the database opens, the write fails.
  globalThis.indexedDB = {
    open() {
      const req = {};
      const store = { put: () => ({}), get: () => ({}) };
      req.result = {
        transaction() {
          const t = { objectStore: () => store };
          setImmediate(() => ((t.error = new Error('QuotaExceededError')), t.onerror()));
          return t;
        },
      };
      setImmediate(() => req.onsuccess());
      return req;
    },
  };
  try {
    const full = await accept(ts);
    assert.equal(full.ok, true);
    assert.match(full.cache_warning, /QuotaExceededError/);
    const bad = await accept(tampered, pkgSha);
    assert.equal(bad.ok, false, 'an invalid package is still not used');
    assert.equal(bad.cache_warning, undefined);
  } finally {
    delete globalThis.indexedDB;
  }
  // Without a tileset the renderer decodes the generated level's grid itself (render.js).
  const cells = gridCells(out.level.grid);
  assert.ok(cells, 'the level grid decodes');
  assert.equal(cells.length, out.level.grid.width * out.level.grid.height);
  assert.ok(cells.includes(1), 'with solid ground');
  console.log(`tileset kept without a cache (${noDb.cache_warning}); level grid decodes to ${cells.length} cells`);
}
console.log('shell smoke test passed');
