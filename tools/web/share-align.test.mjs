// Share alignment (13 sec 6.2, 07 sec 6): the recipient's audio is shifted onto the sharer's
// timeline from the decoded audio, so opening the same share twice, or another share after it,
// does not shift twice. Run: node tools/web/share-align.test.mjs
import assert from 'node:assert/strict';
import { alignedPcm } from '../../web/src/chunks.js';

const rate = 44100;
const sr = 22050;
const original = [Float32Array.from({ length: 1000 }, (_, i) => i + 1), Float32Array.from({ length: 1000 }, (_, i) => -(i + 1))];

// 50 canonical samples late: 100 frames of silence in front at 44.1 kHz
const late = alignedPcm(original, 50, rate, sr);
assert.equal(late[0].length, 1100);
assert.deepEqual(Array.from(late[0].subarray(0, 100)), new Array(100).fill(0));
assert.equal(late[0][100], 1);
assert.equal(late[1][100], -1);

// early: the start is trimmed
const early = alignedPcm(original, -25, rate, sr);
assert.equal(early[0].length, 950);
assert.equal(early[0][0], 51);

// opening the same share again gives the same audio, not a second shift
assert.deepEqual(alignedPcm(original, 50, rate, sr), late);
// another share's offset applies to the decoded audio, and 0 restores it untouched
assert.deepEqual(alignedPcm(original, -25, rate, sr), early);
assert.equal(alignedPcm(original, 0, rate, sr), original);
// the decoded channels are never modified
assert.equal(original[0].length, 1000);
assert.equal(original[0][0], 1);

console.log('share alignment: ok');
