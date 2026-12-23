// Browser-shell helpers that need no engine build: sprite animation frames (render.js) and the
// end-of-session audio with the goal sound (audio.js, 13 sec 5), against stand-ins for the
// canvas and the AudioContext.
// Run: node tools/web/shell-units.test.mjs
import assert from 'node:assert/strict';
import { Renderer, animFrame, gridCells } from '../../web/src/render.js';
import { Player, ctxUsAt, outputLatencyUs, tailFrames } from '../../web/src/audio.js';
import { Controls, RIGHT, JUMP, typingTarget } from '../../web/src/input.js';
import { StoredNumber, afterBoot, beatAt, begin, browserDecode, cueLevel, hiddenPause, exclusive, latest, sectionAt, sectionStartBeats, startUp, shareWait, trackReplaced, wantsBrowserDecode, warningNotes } from '../../web/src/frame.js';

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

await check('a scheduling batch ending inside the loop fade keeps the fade for the rest of the head (13 sec 5)', () => {
  let nodes = 0;
  const gain = () => ({ id: ++nodes, connect() {}, gain: { setValueAtTime() {}, linearRampToValueAtTime() {}, cancelScheduledValues() {} } });
  const started = [];
  const ctx = {
    currentTime: 0,
    sampleRate: 48000,
    destination: {},
    createGain: gain,
    createBuffer: () => ({ copyToChannel() {} }),
    createBufferSource() {
      const src = {
        playbackRate: { value: 1 },
        connect(to) {
          src.to = to;
        },
        start(when, offset, dur) {
          started.push({ when, offset, dur, to: src.to });
        },
        stop() {},
      };
      return src;
    },
  };
  const song = { rate: 48000, channels: 1, frames: 48000, channel: () => new Float32Array(0) };
  const player = new Player(ctx, song);
  player.setLoop(200_000, 800_000);
  // Song 0.7 s plays at context time 0; the first batch reaches 10 ms past the seam at 0.8 s.
  ctx.currentTime = -1.39;
  player.start(700_000, 0);
  const head = started.find((s) => s.to !== player.gain && Math.abs(s.offset - 0.2) < 1e-9);
  assert.ok(head, 'the loop head starts on a fade gain');
  const before = started.length;
  ctx.currentTime = -1.0;
  player.pump();
  const next = started.slice(before).find((s) => Math.abs(s.when - 0.11) < 1e-3);
  assert.ok(next, 'the rest of the head is scheduled 10 ms after the seam');
  assert.equal(next.to, head.to, 'it keeps the fade envelope');
  // Past the fade and before the next seam (0.7 s), segments play at the session gain again.
  ctx.currentTime = -0.95;
  player.pump();
  const later = started.slice(before).filter((s) => s.when >= 0.15 && s.when < 0.7);
  assert.ok(later.length > 0 && later.every((s) => s.to === player.gain));
});

await check('at practice speed the loop tail plays at the same rate as the song (12 sec 6)', () => {
  const rate = 48000;
  const ramp = Float32Array.from({ length: rate }, (_, i) => i / rate);
  const ctx = {
    currentTime: -1.0,
    sampleRate: rate,
    destination: {},
    createGain() {
      return { connect() {}, gain: { setValueAtTime() {}, linearRampToValueAtTime() {}, cancelScheduledValues() {} } };
    },
    createBuffer(ch, n) {
      const b = { n, data: [], copyToChannel(d, c) { b.data[c] = Float32Array.from(d); } };
      return b;
    },
    createBufferSource() {
      return { playbackRate: { value: 1 }, connect() {}, start(when) { this.when = when; }, stop() {} };
    },
  };
  const song = { rate, channels: 1, frames: rate, channel: (_, from, n) => ramp.slice(from, from + n) };
  const player = new Player(ctx, song);
  player.setLoop(200_000, 1_000_000);
  // Song 0.7 s at context time 0 and 75 % speed: the 0.3 s to the seam take 0.4 s.
  player.start(700_000, 0, 750);
  const tailSrc = player.sources.find((x) => x.buffer === player.tail);
  assert.ok(tailSrc && Math.abs(tailSrc.when - 0.4) < 1e-9, 'the tail plays at the seam');
  assert.equal(tailSrc.playbackRate.value, 0.75);
  for (const src of player.sources) assert.equal(src.playbackRate.value, 0.75);
});

await check('a loop that ends at the end of the track still fades its last pass out (13 sec 5)', () => {
  // A 1 s ramp at 48 kHz, looped from 0.2 s to its very end: there is no audio past the seam.
  const rate = 48000;
  const ramp = Float32Array.from({ length: rate }, (_, i) => i / rate);
  const made = [];
  const ramps = [];
  const ctx = {
    currentTime: 0,
    sampleRate: rate,
    destination: {},
    createGain() {
      const g = { connect() {}, gain: { setValueAtTime(v, t) { ramps.push(['set', v, t]); }, linearRampToValueAtTime(v, t) { ramps.push(['ramp', v, t]); }, cancelScheduledValues() {} } };
      return g;
    },
    createBuffer(ch, n) {
      const b = { n, data: [], copyToChannel(d, c) { b.data[c] = Float32Array.from(d); } };
      made.push(b);
      return b;
    },
    createBufferSource() {
      return { playbackRate: { value: 1 }, connect() {}, start(when) { this.when = when; }, stop() {} };
    },
  };
  const song = { rate, channels: 1, frames: rate, channel: (_, from, n) => ramp.slice(from, from + n) };
  const player = new Player(ctx, song);
  player.setLoop(200_000, 1_000_000);
  const tail = player.tail;
  assert.ok(tail, 'a tail is made though nothing follows the loop end');
  assert.equal(tail.n, 2400, '50 ms of frames');
  const d = tail.data[0];
  assert.equal(d[0], ramp[rate - 1], 'it starts on the last frame, with no jump');
  assert.equal(d[1], ramp[rate - 2]);
  assert.equal(d[2399], ramp[rate - 2400]);
  // Song 0.7 s plays at context time 0, so the seam is at 0.3 s: the tail fades out from there.
  ctx.currentTime = -1.0;
  player.start(700_000, 0);
  const tailSrc = player.sources.find((x) => x.buffer === tail);
  assert.ok(tailSrc && Math.abs(tailSrc.when - 0.3) < 1e-9, 'the tail plays at the seam');
  assert.equal(tailSrc.playbackRate.value, 1, 'the tail plays at the session rate');
  assert.ok(ramps.some(([k, v, t]) => k === 'set' && v === 1 && Math.abs(t - 0.3) < 1e-9));
  assert.ok(ramps.some(([k, v, t]) => k === 'ramp' && v === 0 && Math.abs(t - 0.35) < 1e-9), 'the tail fades out over 50 ms');
  // Part of the tail past the end, the rest mirrored before it.
  assert.deepEqual([...tailFrames([Float32Array.from([1, 2, 3, 4, 5])], 3, 2)[0]], [4, 5, 5, 4, 3]);
  // A loop well inside the track keeps the audio after its end as it is.
  const inner = new Player(ctx, song);
  inner.setLoop(200_000, 500_000);
  assert.equal(inner.tail.data[0][0], ramp[24000]);
  assert.equal(inner.tail.data[0][2399], ramp[24000 + 2399]);
});

await check('the beat cue flashes on the grid of the section heard (12 sec 6)', () => {
  // Whole beats: on the beat, then fading over a third of it.
  assert.equal(cueLevel(7, 1), 1);
  assert.equal(cueLevel(7.5, 1), 0);
  // Half beats: the off-beat is a grid time too, and so are quarter beats at div 4.
  assert.equal(cueLevel(7.5, 2), 1);
  assert.equal(cueLevel(7.25, 2), 0, 'between half beats it is dark');
  assert.ok(Math.abs(cueLevel(7.6, 2) - 0.4) < 1e-9, 'a tenth of a beat after the off-beat');
  assert.equal(cueLevel(7.25, 4), 1);
  assert.equal(cueLevel(7.75, 4), 1);
  assert.equal(cueLevel(7.125, 4), 0);
  assert.equal(cueLevel(-0.5, 2), 1, 'before the first beat (count-in) too');
  // Sections by their first beat: 4 beats to a bar, 2 bars to a phrase.
  const st = {
    bars: Array.from({ length: 12 }, (_, i) => ({ start_beat: 4 * i, beats: 4 })),
    phrases: Array.from({ length: 6 }, (_, i) => ({ start_bar: 2 * i, bars: 2 })),
    sections: [{ start_phrase: 0 }, { start_phrase: 2 }, { start_phrase: 5 }],
  };
  const starts = sectionStartBeats(st);
  assert.deepEqual(starts, [0, 16, 40]);
  assert.equal(sectionAt(starts, -0.3), 0);
  assert.equal(sectionAt(starts, 15.99), 0);
  assert.equal(sectionAt(starts, 16), 1);
  assert.equal(sectionAt(starts, 39.5), 1);
  assert.equal(sectionAt(starts, 400), 2);
  assert.equal(sectionAt([], 3), 0);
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

await check('keys typed into a text field stay with the field; their release still counts', () => {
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
    let prevented = 0;
    const key = (type, code, el) =>
      listeners[type]({ code, repeat: false, timeStamp: 0, target: el, preventDefault: () => prevented++ });
    const url = { tagName: 'INPUT', type: 'url' };
    const offset = { tagName: 'INPUT', type: 'number' };
    for (const code of ['KeyA', 'KeyD', 'KeyW', 'KeyZ']) key('keydown', code, url);
    key('keydown', 'ArrowUp', offset);
    key('keydown', 'Space', { tagName: 'DIV', isContentEditable: true });
    assert.equal(controls.buttons, 0);
    assert.equal(prevented, 0, 'the field gets its characters');
    assert.deepEqual(seen, []);
    // a key held on the canvas, then released with the focus in a field, is released
    key('keydown', 'KeyD', { tagName: 'CANVAS' });
    assert.equal(controls.buttons, RIGHT);
    key('keyup', 'KeyD', url);
    assert.equal(controls.buttons, 0);
    // buttons and checkboxes keep the game keys
    key('keydown', 'Space', { tagName: 'BUTTON' });
    key('keydown', 'KeyD', { tagName: 'INPUT', type: 'checkbox' });
    assert.equal(controls.buttons, RIGHT | JUMP);
    assert.ok(typingTarget({ tagName: 'TEXTAREA' }) && typingTarget({ tagName: 'INPUT' }));
    assert.ok(!typingTarget({ tagName: 'INPUT', type: 'range' }) && !typingTarget(null));
  } finally {
    controls.detach();
    delete globalThis.window;
  }
});

await check('the beat cue follows the looped audio past the song end', () => {
  // 500 ms beats, a 4.25 s track that loops from 0 (SPEC-NOTES 57h)
  const beats = { beats: Array.from({ length: 9 }, (_, i) => i * 11025) };
  const [loopStart, endUs] = [0, 4_250_000];
  const audioUs = (t) => (t < endUs ? t : loopStart + ((t - loopStart) % (endUs - loopStart)));
  // the audible beats after the seam are at song time 4.25 s and 4.75 s
  assert.equal(beatAt(beats, audioUs(4_250_000)), 0);
  assert.equal(beatAt(beats, audioUs(4_750_000)), 1);
  // song time itself would put the flash between them
  assert.equal(beatAt(beats, 4_250_000), 8.5);
  assert.equal(beatAt(beats, 2_250_000), 4.5);
});

await check('the audio offset works when the browser refuses storage', () => {
  const refuse = () => {
    throw new Error('SecurityError');
  };
  let told = 0;
  const n = new StoredNumber('k', refuse, () => told++);
  assert.equal(n.value, 0);
  n.value = 42_000;
  n.value = 43_000;
  assert.equal(n.value, 43_000);
  assert.equal(told, 1, 'told once');
  // a store that reads but refuses writes (a full quota) keeps the new value in memory
  const ro = { getItem: () => '7', setItem: refuse };
  const m = new StoredNumber('k', () => ro, () => told++);
  assert.equal(m.value, 7);
  m.value = 9;
  assert.equal(m.value, 9);
  assert.equal(told, 2);
  // a working store keeps it
  const map = new Map();
  const ok = { getItem: (k) => map.get(k) ?? null, setItem: (k, v) => map.set(k, v) };
  new StoredNumber('k', () => ok).value = 5;
  assert.equal(new StoredNumber('k', () => ok).value, 5);
});

await check('tileset imports and the tap test wait for the engine to start', async () => {
  // A stand-in for an engine export: it throws until init() has run, like wasm-bindgen's.
  let started = false;
  const tilesetCheck = (bytes) => {
    if (!started) throw new TypeError("Cannot read properties of undefined (reading 'tileset_check')");
    return { ok: true, n: bytes.length };
  };
  let finish;
  let ready = null;
  const accept = afterBoot(() => ready, tilesetCheck);
  ready = new Promise((r) => (finish = r)); // boot is assigned after the handlers are wired
  let got = null;
  const picked = accept(new Uint8Array(3)).then((r) => (got = r));
  await settle();
  assert.equal(got, null, 'nothing runs before boot ends');
  started = true;
  finish();
  await picked;
  assert.deepEqual(got, { ok: true, n: 3 });
  // a failed boot reaches the handler's catch instead of the engine
  const failed = afterBoot(() => Promise.reject(new Error('no wasm')), tilesetCheck);
  await assert.rejects(failed(new Uint8Array(1)), /no wasm/);
});

await check('a second tap test press while one runs is ignored', async () => {
  let runs = 0;
  let finish;
  const states = [];
  const test = exclusive(
    () => {
      runs++;
      return new Promise((r) => (finish = r));
    },
    (b) => states.push(b),
  );
  const first = test();
  assert.equal(await test(), undefined, 'the press during the test does nothing');
  assert.equal(await test(), undefined);
  assert.equal(runs, 1);
  assert.deepEqual(states, [true], 'the button is off while it runs');
  finish({ offset_us: 1 });
  assert.deepEqual(await first, { offset_us: 1 });
  assert.deepEqual(states, [true, false]);
  // after it ends, a press runs a new test; a failed run frees the button too
  const again = exclusive(async () => {
    runs++;
    throw new Error('no audio');
  });
  await assert.rejects(again(), /no audio/);
  await assert.rejects(again(), /no audio/);
  assert.equal(runs, 3);
});

await check('the song is read from the worker a chunk at a time, ahead of where it plays (13 sec 2)', async () => {
  // A ten-minute stereo song whose audio stays with its owner: every read is recorded.
  const rate = 44100;
  const frames = 600 * rate;
  const reads = [];
  const waiting = [];
  const source = {
    rate,
    channels: 2,
    frames,
    read(from, n) {
      reads.push({ from, n });
      return new Promise((resolve) => waiting.push(() => resolve([new Float32Array(n), new Float32Array(n)])));
    },
  };
  const deliver = async () => {
    while (waiting.length) waiting.shift()();
    await settle();
  };
  const started = [];
  const ctx = {
    currentTime: 0,
    sampleRate: rate,
    destination: {},
    createGain: () => ({ connect() {}, gain: { setValueAtTime() {}, linearRampToValueAtTime() {} } }),
    createBuffer: (c, n) => ({ length: n, copyToChannel() {} }),
    createBufferSource() {
      const src = {
        playbackRate: { value: 1 },
        connect() {},
        start(when, offset, dur) {
          started.push({ when, offset, dur });
        },
        stop() {},
      };
      return src;
    },
  };
  const player = new Player(ctx, source);
  // Before play: only what the first seconds need is read, and play starts with it in place.
  const prep = player.prepare(0);
  assert.deepEqual(reads, [{ from: 0, n: 20 * rate }]);
  await deliver();
  await prep;
  player.start(0, 0.1);
  assert.ok(started.length > 0, 'the start plays at once');
  assert.equal(started[0].offset, 0);
  // Play through the song: no read is longer than a chunk, and the page holds a few at most.
  let held = 0;
  for (let t = 0; t < 600; t += 0.25) {
    ctx.currentTime = t;
    player.pump();
    held = Math.max(held, player.chunks.size + player.loading.size);
    await deliver();
  }
  assert.ok(reads.every((r) => r.n <= 20 * rate), 'each read is one 20 s chunk');
  assert.equal(new Set(reads.map((r) => r.from)).size, reads.length, 'each chunk is read once');
  assert.equal(reads.length, 30, 'the whole song is read once, in order');
  assert.ok(held <= 3, `${held} chunks held at once`);
  // Every frame is scheduled once, back to back.
  let at = 0;
  for (const s of started) {
    assert.ok(Math.abs(s.when - (0.1 + at / rate)) < 1e-6, `a gap or overlap at ${at}`);
    at += Math.round(s.dur * rate);
  }
  assert.equal(at, frames);
});

await check('a chunk that arrives late plays from where the song is by then', async () => {
  const rate = 1000;
  const waiting = [];
  const source = {
    rate,
    channels: 1,
    frames: 60 * rate,
    read: (from, n) => new Promise((resolve) => waiting.push(() => resolve([new Float32Array(n)]))),
  };
  const started = [];
  const ctx = {
    currentTime: 0,
    sampleRate: rate,
    destination: {},
    createGain: () => ({ connect() {}, gain: {} }),
    createBuffer: () => ({ copyToChannel() {} }),
    createBufferSource: () => ({
      playbackRate: { value: 1 },
      connect() {},
      start(when, offset, dur) {
        started.push({ when, offset, dur });
      },
    }),
  };
  const player = new Player(ctx, source);
  const errors = [];
  player.onError = (e) => errors.push(e);
  player.start(5_000_000, 0); // song 5 s at context time 0, nothing read yet
  assert.equal(started.length, 0, 'nothing plays before its chunk is here');
  ctx.currentTime = 0.25;
  waiting.shift()();
  await settle();
  assert.deepEqual(started[0], { when: 0.25, offset: 5.25, dur: 1.5 }, 'it starts 250 ms in, at the song time of now, and runs 1.5 s ahead');
  // a read that fails is reported and not asked for again
  const failing = new Player(ctx, { ...source, read: () => Promise.reject(new Error('gone')) });
  failing.onError = (e) => errors.push(e.message);
  failing.start(0, 0);
  await settle();
  failing.pump();
  await settle();
  assert.deepEqual(errors, ['gone']);
});

await check('a song picked after another wins, whichever file reads first (13 sec 1)', async () => {
  // The file handler's steps: read the file, analyse it, install it, each dropped once a later
  // pick has started.
  const pickSong = latest();
  const installed = [];
  const analysed = [];
  const reads = {};
  const pick = async (name) => {
    const current = pickSong();
    const bytes = await new Promise((r) => (reads[name] = r));
    if (!current()) return;
    analysed.push(name);
    await settle();
    if (!current()) return;
    installed.push(name);
  };
  const a = pick('A');
  const b = pick('B');
  reads.B('b');
  await settle();
  reads.A('a'); // A's read finishes last
  await Promise.all([a, b]);
  await settle();
  assert.deepEqual(analysed, ['B'], 'the earlier pick is not analysed once a later one started');
  assert.deepEqual(installed, ['B']);
  // A pick overtaken while its analysis is out is not installed either.
  const c = pick('C');
  reads.C('c');
  await settle();
  const d = pick('D');
  await c;
  reads.D('d');
  await d;
  await settle();
  assert.deepEqual(installed, ['B', 'D']);
});

await check('an overtaken pick that decoded leaves no song with gone audio (SPEC-NOTES 57s)', async () => {
  // The file handler's steps against a worker like worker.js: every file that decodes replaces
  // the one track and bumps its revision; one that does not decode leaves both as they were.
  let workerRev = 1;
  const answers = {};
  const analyse = (name) =>
    new Promise((resolve, reject) => (answers[name] = (ok) => (ok ? resolve({ rev: ++workerRev }) : reject(new Error('does not decode')))));
  const state = { song: { name: 'old', rev: 1 } };
  const pickSong = latest();
  const pick = async (name) => {
    const current = pickSong();
    try {
      const r = await analyse(name);
      if (!current()) {
        if (trackReplaced(state.song, r.rev)) state.song = null;
        return;
      }
      state.song = { name, rev: r.rev };
    } catch {
      // reported if still current; the song stays as it was
    }
  };
  // A is overtaken by B while being analysed, A decodes, then B fails.
  const a = pick('A');
  const b = pick('B');
  answers.A(true);
  await a;
  answers.B(false);
  await b;
  assert.equal(state.song, null, "the old song's track was replaced by A, so it is not playable");
  // A file that does not decode keeps the song it had.
  state.song = { name: 'C', rev: workerRev };
  const c = pick('D');
  answers.D(false);
  await c;
  assert.deepEqual(state.song, { name: 'C', rev: workerRev });
  // An overtaken pick that does not decode keeps it too.
  const e = pick('E');
  const f = pick('F');
  answers.E(false);
  await e;
  assert.equal(state.song.name, 'C');
  answers.F(true);
  await f;
  assert.equal(state.song.name, 'F');
  assert.equal(trackReplaced(null, 5), false);
  assert.equal(trackReplaced({ rev: 3 }, undefined), false);
});

await check('a play session started while its context resumes can be stopped and does not start', async () => {
  // A context whose resume() waits until it is released; close() rejects a pending resume,
  // as browsers do.
  const deferredCtx = ({ rejectOnClose = false } = {}) => {
    let release;
    let fail;
    const ctx = {
      closed: 0,
      resume: () =>
        new Promise((res, rej) => {
          release = res;
          fail = rej;
        }),
      close: async () => {
        ctx.closed++;
        if (rejectOnClose) fail(new Error('InvalidStateError'));
      },
      release: () => release(),
    };
    return ctx;
  };
  for (const rejectOnClose of [false, true]) {
    const ctx = deferredCtx({ rejectOnClose });
    const run = startUp(ctx);
    const going = run.resume();
    await settle();
    assert.equal(run.cancel(), true, 'Stop while the context resumes ends the session');
    assert.equal(run.cancel(), false, 'a second Stop does nothing');
    await settle();
    assert.equal(ctx.closed, 1, 'the unused context is closed once');
    ctx.release();
    assert.equal(await going, false, `the session does not go on (close rejects: ${rejectOnClose})`);
  }
  // Not cancelled: it goes on, and a later Stop finishes the player, which closes the context.
  const ctx = deferredCtx();
  const run = startUp(ctx);
  const going = run.resume();
  ctx.release();
  assert.equal(await going, true);
  const finished = [];
  run.adopt({ finish: (b) => finished.push(b) });
  assert.equal(run.cancel(), true);
  await settle();
  assert.deepEqual(finished, [null]);
  assert.equal(ctx.closed, 0, 'the player closes it, not the start-up');
  // A resume that fails without a Stop is an error for the caller.
  const bad = startUp({ resume: async () => { throw new Error('no audio device'); }, close: async () => {} });
  await assert.rejects(bad.resume(), /no audio device/);
});

await check('the service worker deletes only old Beatstep caches', async () => {
  const { readFileSync } = await import('node:fs');
  const vm = await import('node:vm');
  const src = readFileSync(new URL('../../web/sw.js', import.meta.url), 'utf8');
  const handlers = {};
  const deleted = [];
  const names = ['beatstep-shell-old1', 'other-app-offline-v1', 'beatstep-tilesets', 'workbox-precache'];
  const sandbox = {
    self: { addEventListener: (t, f) => (handlers[t] = f), skipWaiting: async () => {}, clients: { claim: async () => {} } },
    caches: {
      keys: async () => names.slice(),
      delete: async (k) => deleted.push(k),
    },
    location: { origin: 'https://example.test' },
    URL,
  };
  vm.runInNewContext(src, sandbox);
  const current = vm.runInNewContext('CACHE', sandbox);
  names.push(current);
  let done;
  handlers.activate({ waitUntil: (p) => (done = p) });
  await done;
  assert.deepEqual(deleted, ['beatstep-shell-old1'], `kept the current ${current} and every cache that is not the shell's`);
});

await check('a session that starts on a hidden page waits for Resume', async () => {
  const fakeGame = () => {
    const g = { anchor: null, paused: 0, calls: [] };
    g.start = (c, s) => { g.calls.push('start'); g.anchor = [c, s]; };
    g.pause = (c) => { g.calls.push('pause'); if (g.anchor) { g.paused = g.anchor[1] + (c - g.anchor[0]); g.anchor = null; } return g.paused; };
    return g;
  };
  const fakePlayer = () => ({ started: [], start(s, at, sp) { this.started.push([s, at, sp]); } });
  const g = fakeGame();
  const p = fakePlayer();
  assert.equal(begin(g, p, 2_000_000, 5.15, 1000, true), false);
  assert.deepEqual(p.started, [], 'no audio on a hidden page');
  assert.equal(g.anchor, null, 'the game is paused');
  assert.equal(g.paused, 2_000_000, 'at the song start, so Resume plays from there');
  const g2 = fakeGame();
  const p2 = fakePlayer();
  assert.equal(begin(g2, p2, 2_000_000, 5.15, 750, false), true);
  assert.deepEqual(p2.started, [[2_000_000, 5.15, 750]]);
  assert.deepEqual(g2.anchor, [5.15e6, 2_000_000]);
});

await check('only the newest of two overlapping tileset picks counts', async () => {
  const pick = latest();
  const a = pick();
  const b = pick();
  // A finishes reading after B: A is dropped, B still counts
  assert.equal(a(), false);
  assert.equal(b(), true);
});

await check('hiding the page during a death fade holds the respawn', async () => {
  const g = (playing, waiting) => ({ playing: () => playing, waiting_for_respawn: () => waiting });
  assert.equal(hiddenPause(g(true, false)), 'play');
  // dead: the game is paused for the fade, so the play pause did not apply before
  assert.equal(hiddenPause(g(false, true)), 'respawn');
  assert.equal(hiddenPause(g(false, false)), null, 'paused already or finished: nothing to hold');
  // a death found while rolling back: still playing, already waiting for the respawn
  assert.equal(hiddenPause(g(true, true)), 'respawn', 'the pending respawn is held');
});

await check('a start during a death fade cancels the fade, so its stop does not cut the new playback', async () => {
  const ctx = fakeCtx();
  ctx.createBuffer = () => ({ copyToChannel() {} });
  const sources = ctx.createBufferSource;
  ctx.createBufferSource = () => Object.assign(sources(), { playbackRate: { value: 1 } });
  const player = new Player(ctx, pcm);
  player.start(0, 0);
  player.fadeOut(0.02);
  player.start(500000, 0.1);
  await new Promise((r) => setTimeout(r, 60));
  assert.ok(player.anchor, 'the new playback keeps its anchor');
  assert.equal(player.gain.gain.value, 1, 'the volume is back');
  player.fadeOut(0.02);
  await new Promise((r) => setTimeout(r, 60));
  assert.equal(player.anchor, null, 'a fade left alone still stops');
});

await check('a file only the browser can decode is decoded there and interleaved (ING-05)', async () => {
  const unsupported = JSON.stringify({ diagnostics: [{ level: 'error', code: 'ING_UNSUPPORTED', message: 'opus' }] });
  assert.equal(wantsBrowserDecode(unsupported), true);
  assert.equal(wantsBrowserDecode(JSON.stringify({ diagnostics: [{ code: 'ING_TOO_LONG' }] })), false);
  assert.equal(wantsBrowserDecode('that song is no longer loaded'), false);
  assert.equal(wantsBrowserDecode(undefined), false);
  const bytes = new Uint8Array([1, 2, 3]).buffer;
  let given = null;
  const ctx = {
    async decodeAudioData(b) {
      given = b;
      const chans = [new Float32Array([0.1, 0.2, 0.3]), new Float32Array([-0.1, -0.2, -0.3])];
      return { numberOfChannels: 2, length: 3, sampleRate: 44100, getChannelData: (c) => chans[c] };
    },
  };
  const pcm = await browserDecode(ctx, bytes);
  assert.notEqual(given, bytes, 'the decoder gets a copy');
  assert.equal(bytes.byteLength, 3, 'the bytes stay usable to send on');
  assert.equal(pcm.rate, 44100);
  assert.equal(pcm.channels, 2);
  assert.deepEqual(Array.from(pcm.interleaved), Array.from(new Float32Array([0.1, -0.1, 0.2, -0.2, 0.3, -0.3])));
});

await check('an analysis, a tileset and a level keep their warnings to show until dismissed', () => {
  const diags = JSON.stringify([
    { level: 'warning', code: 'ING_PARTIAL_DECODE', message: 'Part of this file is damaged; the readable part was used.' },
    { level: 'info', code: 'ING_NO_GAPLESS_INFO', message: 'no padding info' },
    { level: 'warning', code: 'BEAT_LOW_CONFIDENCE', message: 'The beat is hard to find.' },
    { level: 'warning', code: 'BEAT_LOW_CONFIDENCE', message: 'The beat is hard to find.' },
  ]);
  assert.deepEqual(warningNotes(diags), ['Part of this file is damaged; the readable part was used.', 'The beat is hard to find.']);
  assert.deepEqual(warningNotes('[]'), []);
  assert.deepEqual(warningNotes(undefined), []);
  assert.deepEqual(warningNotes('not json'), []);
  // A level's warnings from generation, such as dropped actions, are kept the same way.
  assert.deepEqual(warningNotes([{ level: 'warning', code: 'GEN_FALLBACK', message: '3 planned actions had no jump that fits' }]), ['3 planned actions had no jump that fits']);
  // A tileset's diagnostics come as a list.
  assert.deepEqual(warningNotes([{ level: 'warning', code: 'TS_PHYSICS_FALLBACK', message: 'default physics used' }, { level: 'info', code: 'X' }]), ['default physics used']);
});

await check('a share waits until the picked song has loaded (SPEC-NOTES 83j)', () => {
  assert.match(shareWait({ name: 'a' }, true), /still loading/);
  assert.match(shareWait(null, true), /still loading/);
  assert.match(shareWait(null, false), /Pick your copy/);
  assert.equal(shareWait({ name: 'a' }, false), null);
});

console.log(`shell units: ${checks} checks passed`);
