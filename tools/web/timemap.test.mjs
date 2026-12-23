// web/src/timemap.js: a share's time map is computed against the decoded file, so warping
// the same song again (a second import of the share, another share, or "play anyway") starts
// from the original audio, never from the previous warp's output. The warp is read a range at
// a time from the decoded audio, which stays in the worker (SPEC-NOTES 57l, 92b).
// Run: node tools/web/timemap.test.mjs
import assert from 'node:assert/strict';
import { warpAudio, warpedReader, toRecipient } from '../../web/src/timemap.js';
import { MAX_PAD_SECONDS, MAX_READ_SECONDS } from '../../web/src/chunks.js';

let checks = 0;
async function check(name, fn) {
  await fn();
  checks++;
  console.log(`ok ${name}`);
}

const rate = 44100;
const frames = 5 * rate;
const tone = new Float32Array(frames);
for (let i = 0; i < frames; i++) tone[i] = Math.sin((2 * Math.PI * 440 * i) / rate);
const reads = [];
const reader = (chs) => async (from, n) => {
  reads.push({ from, n });
  return chs.map((ch) => ch.slice(from, Math.min(ch.length, from + n)));
};
const read0 = reader([tone, tone]);
const song = () => ({ rate, channels: 2, frames0: frames, frames, read0, read: read0 });
// The song as the player hears it, read in 20 s pieces (or `piece` frames).
async function hear(s, piece = 20 * s.rate) {
  const out = Array.from({ length: s.channels }, () => new Float32Array(s.frames));
  for (let f = 0; f < s.frames; f += piece) {
    const n = Math.min(piece, s.frames - f);
    const got = await s.read(f, n);
    for (let c = 0; c < s.channels; c++) out[c].set(got[c].subarray(0, n), f);
  }
  return out;
}
// The warp done whole, as the shell did before the audio stayed in the worker.
function warpWhole(ch, map, n, r) {
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const p = toRecipient(map, i / r) * r;
    const j = Math.floor(p);
    if (j >= 0 && j + 1 < ch.length) {
      const f = p - j;
      out[i] = ch[j] * (1 - f) + ch[j + 1] * f;
    }
  }
  return out;
}

const maps = [
  { kind: 'linear', a: 1.02, c: 300, offset_samples: 300 },
  { kind: 'offset', a: 1, c: -2205, offset_samples: -2205 },
  { kind: 'anchors', a: 1.02, c: 0, offset_samples: 0, anchors: [[0, 0], [22050, 21618], [66150, 64853], [110250, 108088]] },
];

for (const map of maps) {
  await check(`${map.kind}: warping twice gives the same audio as warping once`, async () => {
    const once = song();
    warpAudio(once, map);
    const twice = song();
    warpAudio(twice, map);
    warpAudio(twice, map);
    assert.equal(twice.frames, once.frames);
    assert.notEqual(once.frames, frames, 'the map changes the length');
    const a = await hear(once);
    const b = await hear(twice);
    for (let c = 0; c < 2; c++) assert.deepEqual(b[c], a[c]);
  });
}

await check('read in pieces, the warp is the same audio as the warp done whole', async () => {
  for (const map of [maps[0], maps[2]]) {
    const s = song();
    warpAudio(s, map);
    const whole = warpWhole(tone, map, s.frames, rate / 22050);
    for (const piece of [s.frames, 20 * rate, 4410, 777]) assert.deepEqual((await hear(s, piece))[0], whole, `${map.kind} in pieces of ${piece}`);
  }
});

await check('a read asks the decoded audio for the frames under it, and at most 30 s of them', async () => {
  const s = song();
  warpAudio(s, maps[0]);
  reads.length = 0;
  await s.read(44100, 4410);
  assert.equal(reads.length, 1);
  assert.ok(reads[0].n <= 4410 / 1.02 + 3 && reads[0].n >= 4410 / 1.02 - 3, `read ${reads[0].n} frames`);
  // A map that squeezes 50 s of audio into 5 s (at 100 Hz): a whole read spans more than 30 s
  // of the decoded audio, so it is read in parts, and the audio is the same.
  const slow = Float32Array.from({ length: 5000 }, (_, i) => i % 7);
  const squeeze = { kind: 'linear', a: 0.1, c: 0 };
  const r100 = warpedReader(reader([slow]), 5000, 1, 100, squeeze);
  reads.length = 0;
  const got = (await r100(0, 500))[0];
  assert.ok(reads.length > 1 && reads.every((x) => x.n <= MAX_READ_SECONDS * 100), JSON.stringify(reads));
  assert.deepEqual(got, warpWhole(slow, squeeze, 500, 100 / 22050));
});

await check('a second share warps from the original, and identity restores it', async () => {
  const s = song();
  warpAudio(s, maps[0]);
  warpAudio(s, maps[1]);
  const direct = song();
  warpAudio(direct, maps[1]);
  assert.equal(s.frames, direct.frames);
  assert.deepEqual((await hear(s))[0], (await hear(direct))[0]);
  warpAudio(s, { kind: 'identity' });
  assert.equal(s.frames, frames);
  assert.equal(s.read, read0);
  assert.deepEqual((await hear(s))[0], tone);
});

await check('a map over the padding budget changes nothing; the session stops before a warp', async () => {
  const s = song();
  const before = s.read;
  const stops = [];
  // a tampered linear map: the last sample would land days into the bundle
  assert.equal(warpAudio(s, { kind: 'linear', a: 1e5, c: 0 }, () => stops.push(s.read)), false);
  assert.equal(warpAudio(s, { kind: 'linear', a: Infinity, c: 0 }, () => stops.push(s.read)), false);
  assert.equal(warpAudio(s, { kind: 'offset', offset_samples: (MAX_PAD_SECONDS + 1) * 22050 }, () => stops.push(s.read)), false);
  assert.equal(stops.length, 0);
  assert.equal(s.read, before);
  assert.equal(s.frames, frames);
  // within the budget: stopped once, with the old reader still in place
  assert.equal(warpAudio(s, maps[0], () => stops.push(s.read)), true);
  assert.deepEqual(stops, [before]);
  assert.notEqual(s.frames, frames);
});

console.log(`timemap: ${checks} checks passed`);
