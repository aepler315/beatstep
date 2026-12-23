// Share alignment (13 sec 6.2, 07 sec 6): the recipient's audio is shifted onto the sharer's
// timeline from the decoded audio, so opening the same share twice, or another share after it,
// does not shift twice. The shifted song is read a range at a time from the decoded audio,
// which stays in the worker (SPEC-NOTES 57l). Run: node tools/web/share-align.test.mjs
import assert from 'node:assert/strict';
import { alignShift, alignSong, shiftedReader, MAX_PAD_SECONDS } from '../../web/src/chunks.js';

const rate = 44100;
const sr = 22050;
const original = [Float32Array.from({ length: 1000 }, (_, i) => i + 1), Float32Array.from({ length: 1000 }, (_, i) => -(i + 1))];
// The worker's reads: frames [from, from + n), cut short at the end. Each one is recorded.
const reads = [];
const read0 = async (from, n) => {
  reads.push(n);
  return original.map((ch) => ch.slice(from, Math.min(ch.length, from + n)));
};
const decoded = () => ({ rate, channels: 2, frames0: 1000, read0, read: read0, frames: 1000 });
// The whole song as the player hears it, read in pieces of `piece` frames.
async function hear(song, piece = 137) {
  const out = [new Float32Array(song.frames), new Float32Array(song.frames)];
  for (let f = 0; f < song.frames; f += piece) {
    const n = Math.min(piece, song.frames - f);
    const got = await song.read(f, n);
    for (let c = 0; c < 2; c++) out[c].set(got[c].subarray(0, n), f);
  }
  return out;
}
const shifted = async (offset) => {
  const s = decoded();
  assert.equal(alignSong(s, offset, sr, () => {}), true);
  return hear(s);
};

// 50 canonical samples late: 100 frames of silence in front at 44.1 kHz
const late = await shifted(50);
assert.equal(late[0].length, 1100);
assert.deepEqual(Array.from(late[0].subarray(0, 100)), new Array(100).fill(0));
assert.equal(late[0][100], 1);
assert.equal(late[1][100], -1);
assert.equal(late[0][1099], 1000);

// early: the start is trimmed
const early = await shifted(-25);
assert.equal(early[0].length, 950);
assert.equal(early[0][0], 51);
assert.equal(early[1][949], -1000);

// a read never asks the decoded audio for more than the range asked for, and past the end
// gives silence
reads.length = 0;
const r = shiftedReader(read0, 1000, 2, 100);
assert.deepEqual(Array.from((await r(0, 50))[0]), new Array(50).fill(0));
assert.deepEqual(reads, [], 'the padding is not read');
assert.deepEqual(Array.from((await r(1090, 20))[0]), [991, 992, 993, 994, 995, 996, 997, 998, 999, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
assert.deepEqual(reads, [10]);

// opening the same share again gives the same audio, not a second shift
{
  const s = decoded();
  alignSong(s, 50, sr, () => {});
  alignSong(s, 50, sr, () => {});
  assert.deepEqual(await hear(s), late);
  // another share's offset applies to the decoded audio, and 0 restores it untouched
  alignSong(s, -25, sr, () => {});
  assert.deepEqual(await hear(s), early);
  alignSong(s, 0, sr, () => {});
  assert.equal(s.read, read0);
  assert.equal(s.frames, 1000);
  assert.deepEqual(await hear(s), original);
}

// a share's offset may not make the song longer than the padding budget: a tampered excerpt
// once gave 256 million canonical samples, 2 GB per channel at 44.1 kHz (SPEC-NOTES 83e)
assert.equal(alignShift(256_000_000, rate, sr), null);
assert.equal(alignShift(MAX_PAD_SECONDS * sr + 1, rate, sr), null);
assert.equal(alignShift(MAX_PAD_SECONDS * 100, 100, 100), MAX_PAD_SECONDS * 100);
// trimming is never over the budget
assert.equal(alignShift(-256_000_000, rate, sr), -512_000_000);
{
  const s = decoded();
  alignSong(s, -256_000_000, sr, () => {});
  assert.equal(s.frames, 0);
}

// the running session stops before the reader it plays from is replaced (13 sec 6.2)
{
  const song = decoded();
  const seen = [];
  assert.equal(alignSong(song, 50, sr, () => seen.push(song.read)), true);
  assert.deepEqual(seen, [read0], 'stopped once, while the old reader was still in place');
  assert.equal(song.frames, 1100);
  // play anyway (offset 0) also stops the session, and restores the decoded audio
  assert.equal(alignSong(song, 0, sr, () => seen.push(song.read)), true);
  assert.equal(seen.length, 2);
  assert.equal(song.read, read0);
  assert.equal(song.frames, 1000);
  // over the budget: nothing stops and nothing changes
  assert.equal(alignSong(song, 256_000_000, sr, () => seen.push(song.read)), false);
  assert.equal(seen.length, 2);
  assert.equal(song.read, read0);
  assert.equal(song.frames, 1000);
}

console.log('share alignment: ok');
