// web/src/timemap.js: a share's time map is computed against the decoded file, so warping
// the same song again (a second import of the share, another share, or "play anyway") starts
// from the original PCM, never from the previous warp's output.
// Run: node tools/web/timemap.test.mjs
import assert from 'node:assert/strict';
import { warpAudio } from '../../web/src/timemap.js';
import { MAX_PAD_SECONDS } from '../../web/src/chunks.js';

let checks = 0;
function check(name, fn) {
  fn();
  checks++;
  console.log(`ok ${name}`);
}

const rate = 44100;
const frames = 5 * rate;
const tone = new Float32Array(frames);
for (let i = 0; i < frames; i++) tone[i] = Math.sin((2 * Math.PI * 440 * i) / rate);
const song = () => ({ rate, frames, pcm: [tone.slice(), tone.slice()] });

const maps = [
  { kind: 'linear', a: 1.02, c: 300, offset_samples: 300 },
  { kind: 'offset', a: 1, c: -2205, offset_samples: -2205 },
  { kind: 'anchors', a: 1.02, c: 0, offset_samples: 0, anchors: [[0, 0], [22050, 21618], [66150, 64853], [110250, 108088]] },
];

for (const map of maps) {
  check(`${map.kind}: warping twice gives the same audio as warping once`, () => {
    const once = song();
    warpAudio(once, map);
    const twice = song();
    warpAudio(twice, map);
    warpAudio(twice, map);
    assert.equal(twice.frames, once.frames);
    assert.notEqual(once.frames, frames, 'the map changes the length');
    for (let c = 0; c < 2; c++) assert.deepEqual(twice.pcm[c], once.pcm[c]);
  });
}

check('a second share warps from the original, and identity restores it', () => {
  const s = song();
  warpAudio(s, maps[0]);
  warpAudio(s, maps[1]);
  const direct = song();
  warpAudio(direct, maps[1]);
  assert.equal(s.frames, direct.frames);
  assert.deepEqual(s.pcm[0], direct.pcm[0]);
  warpAudio(s, { kind: 'identity' });
  assert.equal(s.frames, frames);
  assert.deepEqual(s.pcm[0], tone);
});

check('a map over the padding budget changes nothing; the session stops before a warp', () => {
  const s = song();
  const before = s.pcm;
  const stops = [];
  // a tampered linear map: the last sample would land days into the bundle
  assert.equal(warpAudio(s, { kind: 'linear', a: 1e5, c: 0 }, () => stops.push(s.pcm)), false);
  assert.equal(warpAudio(s, { kind: 'linear', a: Infinity, c: 0 }, () => stops.push(s.pcm)), false);
  assert.equal(warpAudio(s, { kind: 'offset', offset_samples: (MAX_PAD_SECONDS + 1) * 22050 }, () => stops.push(s.pcm)), false);
  assert.equal(stops.length, 0);
  assert.equal(s.pcm, before);
  assert.equal(s.frames, frames);
  // within the budget: stopped once, with the old PCM still in place
  assert.equal(warpAudio(s, maps[0], () => stops.push(s.pcm)), true);
  assert.deepEqual(stops, [before]);
  assert.notEqual(s.frames, frames);
});

console.log(`timemap: ${checks} checks passed`);
