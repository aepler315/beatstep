// Browser-shell helpers that need no engine build: sprite animation frames (render.js) and the
// end-of-session audio with the goal sound (audio.js, 13 sec 5), against stand-ins for the
// canvas and the AudioContext.
// Run: node tools/web/shell-units.test.mjs
import assert from 'node:assert/strict';
import { Renderer, animFrame } from '../../web/src/render.js';
import { Player } from '../../web/src/audio.js';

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

console.log(`shell units: ${checks} checks passed`);
