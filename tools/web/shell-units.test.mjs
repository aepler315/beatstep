// Browser-shell helpers that need no engine build: sprite animation frames (render.js) and the
// end-of-session audio with the goal sound (audio.js, 13 sec 5), against stand-ins for the
// canvas and the AudioContext.
// Run: node tools/web/shell-units.test.mjs
import assert from 'node:assert/strict';
import { Renderer, animFrame, gridCells } from '../../web/src/render.js';
import { Player, ctxUsAt, outputLatencyUs } from '../../web/src/audio.js';
import { Controls, RIGHT, JUMP } from '../../web/src/input.js';

let checks = 0;
async function check(name, fn) {
  await fn();
  checks++;
  console.log(`ok ${name}`);
}

const settle = () => new Promise((r) => setImmediate(r));

await check('animation frames stay in range before song time 0', () => {
  // Play starts 150 ms ahead, so the first frames draw at a negative song time.
  const tiles = {
    fps: { frames: [[0, 0, 16, 16], [16, 0, 16, 16]], anim: 'fps', fps: 8, atlas: 0 },
    beat: { frames: [[0, 0, 16, 16], [16, 0, 16, 16], [32, 0, 16, 16]], anim: 'beat', atlas: 0 },
  };
  const view = { info: () => JSON.stringify({ tiles, atlases: [], parallax: [] }) };
  const r = new Renderer({ getContext: () => ({}) }, view);
  for (const songS of [-0.15, -0.1, -0.01, 0, 0.1, 1.3]) {
    const f = r.frameOf('fps', 0, songS);
    assert.ok(Array.isArray(f.rect), `fps frame at ${songS} s`);
  }
  for (const beat of [-2.5, -1, -0.2, 0, 4.7]) assert.ok(Array.isArray(r.frameOf('beat', beat, 0).rect), `beat frame at ${beat}`);
  assert.equal(animFrame(tiles.fps, 0, -0.1), 1, 'one frame before 0 at 8 FPS is the last of 2');
  for (const anim of ['beat', 'halfbeat', 'bar', 'fps']) {
    const t = { frames: [1, 2, 3], anim, fps: 8 };
    for (let x = -20; x <= 20; x += 0.37) {
      const i = animFrame(t, x, x);
      assert.ok(Number.isInteger(i) && i >= 0 && i < 3, `${anim} at ${x}: ${i}`);
    }
  }
});

/** An AudioContext stand-in that records what happens to it. */
function fakeCtx({ badSound = false } = {}) {
  const log = [];
  const sources = [];
  const node = () => ({ connect() {}, gain: { value: 1, setValueAtTime() {}, linearRampToValueAtTime() {}, cancelScheduledValues() {} } });
  const ctx = {
    log,
    sources,
    currentTime: 0,
    sampleRate: 48000,
    destination: {},
    closed: false,
    createGain: node,
    decodeAudioData: async () => {
      await settle();
      if (badSound) throw new Error('undecodable');
      log.push('decoded');
      return { duration: 0.5 };
    },
    createBufferSource() {
      const s = {
        connect() {},
        onended: null,
        start() {
          log.push(ctx.closed ? 'started after close' : 'started');
        },
        stop() {
          log.push('song stopped');
        },
      };
      sources.push(s);
      return s;
    },
    async close() {
      ctx.closed = true;
      log.push('closed');
    },
  };
  return ctx;
}
const pcm = { rate: 48000, channels: 1, frames: 48000, channel: () => new Float32Array(0) };

await check('the goal sound plays to its end before the context closes (13 sec 5)', async () => {
  const ctx = fakeCtx();
  const player = new Player(ctx, pcm);
  const song = ctx.createBufferSource();
  player.sources.push(song);
  const done = player.finish(new Uint8Array([1, 2, 3]));
  assert.deepEqual(ctx.log, ['song stopped'], 'the song stops at once');
  for (let i = 0; i < 5; i++) await settle();
  assert.deepEqual(ctx.log, ['song stopped', 'decoded', 'started'], 'the goal sound plays on an open context');
  assert.equal(ctx.closed, false, 'still open while the goal sound plays');
  ctx.sources.at(-1).onended();
  await done;
  assert.deepEqual(ctx.log, ['song stopped', 'decoded', 'started', 'closed']);
});

await check('without a goal sound, or with one that does not decode, the context closes', async () => {
  for (const [bytes, bad] of [
    [null, false],
    [new Uint8Array(0), false],
    [new Uint8Array([9]), true],
  ]) {
    const ctx = fakeCtx({ badSound: bad });
    await new Player(ctx, pcm).finish(bytes);
    assert.equal(ctx.closed, true);
    assert.ok(!ctx.log.includes('started'));
  }
});

await check('context time is on the scheduling clock on both paths, so output latency comes off once (12 sec 1)', () => {
  // 100 ms of output latency: the speakers play context time t − 0.1 s while currentTime is t.
  const latUs = 100_000;
  const perfNow = performance.now();
  const ctxS = 50;
  const withTs = { currentTime: ctxS, outputLatency: 0.1, baseLatency: 0, getOutputTimestamp: () => ({ contextTime: ctxS - 0.1, performanceTime: perfNow }) };
  const fallback = { currentTime: ctxS, outputLatency: 0.1, baseLatency: 0 };
  assert.equal(outputLatencyUs(withTs), latUs);
  const a = ctxUsAt(withTs, perfNow, latUs);
  const b = ctxUsAt(fallback, perfNow, latUs);
  assert.ok(Math.abs(a - ctxS * 1e6) < 1, `output-timestamp path ${a}`);
  assert.ok(Math.abs(b - ctxS * 1e6) < 5_000, `currentTime path ${b}`);
  // The Game subtracts the latency once: what is heard is what the speakers play.
  assert.ok(Math.abs(a - latUs - (ctxS - 0.1) * 1e6) < 1);
  // An event 20 ms later maps 20 ms later.
  assert.ok(Math.abs(ctxUsAt(withTs, perfNow + 20, latUs) - a - 20_000) < 1);
  // The default latency is the one the browser reports.
  assert.ok(Math.abs(ctxUsAt(withTs, perfNow) - a) < 1);
});

await check("without a tileset, the level's collision grid is drawn as plain shapes", () => {
  // Bottom row: solid, solid, one-way, hazard; top row empty (03 sec 5: (code, run) LEB128, base64).
  const rle = Buffer.from([1, 2, 2, 1, 3, 1, 0, 4]).toString('base64');
  const grid = { width: 4, height: 2, origin_ty: 0, rle };
  assert.deepEqual([...gridCells(grid)], [1, 1, 2, 3, 0, 0, 0, 0]);
  assert.equal(gridCells({ ...grid, height: 3 }), null, 'too few cells');
  assert.equal(gridCells({ ...grid, rle: Buffer.from([4, 8]).toString('base64') }), null, 'unknown code');
  // A 200-cell run takes two LEB128 bytes.
  assert.equal(gridCells({ width: 200, height: 1, origin_ty: 0, rle: Buffer.from([1, 0xc8, 0x01]).toString('base64') }).length, 200);

  const calls = [];
  const rec = new Proxy(
    {},
    {
      get: (t, k) => (k in t ? t[k] : (...args) => calls.push([k, t.fillStyle, ...args])),
      set: (t, k, v) => ((t[k] = v), true),
    },
  );
  const r = new Renderer({ getContext: () => rec, clientWidth: 320, clientHeight: 140, width: 320, height: 140 }, null);
  const level = { grid, checkpoints: [], goal: { tx: 3, ty: 1 } };
  r.setLevel(level, null, null);
  globalThis.window = { devicePixelRatio: 1 };
  try {
    r.draw([0, 0, 0, 0, 1, 0, 0, 0, 0, 0], 0, 0);
  } finally {
    delete globalThis.window;
  }
  const rects = (color) => calls.filter(([k, c]) => k === 'fillRect' && c === color);
  assert.equal(rects('#7a8bb5').length, 2, 'two solid blocks');
  assert.equal(rects('#9fb0d8').length, 1, 'one one-way ledge');
  assert.equal(calls.filter(([k, c]) => k === 'fill' && c === '#e05555').length, 1, 'one hazard');
});

await check('two keys on one button release it only together; autorepeat of a missed press counts', () => {
  const listeners = {};
  const target = () => ({
    addEventListener: (type, fn) => (listeners[type] = fn),
    removeEventListener: (type) => delete listeners[type],
  });
  globalThis.window = target();
  const seen = [];
  const controls = new Controls((b) => seen.push(b));
  try {
    controls.attach({ ...target(), getBoundingClientRect: () => ({ left: 0, width: 1 }) });
    const key = (type, code, repeat = false) => listeners[type]({ code, repeat, timeStamp: 0, preventDefault() {} });
    key('keydown', 'ArrowRight');
    key('keydown', 'KeyD');
    key('keyup', 'ArrowRight');
    assert.equal(controls.buttons, RIGHT, 'D still holds right');
    key('keydown', 'KeyD', true);
    assert.equal(controls.buttons, RIGHT);
    key('keyup', 'KeyD');
    assert.equal(controls.buttons, 0);
    assert.deepEqual(seen, [RIGHT, 0], 'one change each way');
    // A key held across a blur: its autorepeat counts as the press.
    key('keydown', 'Space');
    listeners.blur();
    assert.equal(controls.buttons, 0);
    key('keydown', 'Space', true);
    assert.equal(controls.buttons, JUMP);
    key('keydown', 'Space', true);
    key('keyup', 'Space');
    assert.deepEqual(seen, [RIGHT, 0, JUMP, 0, JUMP, 0]);
  } finally {
    controls.detach();
    delete globalThis.window;
  }
});

console.log(`shell units: ${checks} checks passed`);
