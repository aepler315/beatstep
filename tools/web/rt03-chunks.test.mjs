// RT-03 (spec 15): chunked playback seams have no gap and no overlap, and are sample-exact.
// Run: node tools/web/rt03-chunks.test.mjs
import assert from 'node:assert/strict';
import { planSegments, audioFrameAt, ctxTimeOf, usToFrame, frameToUs, chunkOf, CHUNK_SECONDS } from '../../web/src/chunks.js';

let checks = 0;
function check(name, fn) {
  fn();
  checks++;
  console.log(`ok ${name}`);
}

for (const rate of [44100, 48000, 22050, 96000]) {
  const chunk = CHUNK_SECONDS * rate;
  const totalFrames = 3 * 60 * rate + 12345;

  check(`${rate} Hz: segments tile the song without gaps or overlaps`, () => {
    for (const from of [0, 1, chunk - 1, chunk, 7 * rate + 333]) {
      const segs = planSegments({ rate, totalFrames, loop: null, from, until: totalFrames + 999 });
      let f = from;
      for (const s of segs) {
        assert.equal(s.songFrame, f, 'contiguous');
        assert.equal(s.audioFrame, s.songFrame, 'no loop: audio = song');
        assert.ok(s.frames > 0);
        const c = chunkOf(s.audioFrame, rate);
        assert.ok(s.audioFrame + s.frames <= c.from + c.frames, 'inside one chunk');
        f += s.frames;
      }
      assert.equal(f, totalFrames, 'ends at the last frame');
    }
  });

  check(`${rate} Hz: equal-rate seams land on exact context frames`, () => {
    const segs = planSegments({ rate, totalFrames, loop: null, from: 5 * rate + 17, until: totalFrames });
    const anchorCtx = 3.217;
    let prevEnd = null;
    for (const s of segs) {
      const t0 = ctxTimeOf(s.songFrame, segs[0].songFrame, anchorCtx, rate, rate);
      const t1 = ctxTimeOf(s.songFrame + s.frames, segs[0].songFrame, anchorCtx, rate, rate);
      const f0 = t0 * rate;
      assert.ok(Math.abs(f0 - Math.round(f0)) < 1e-6, 'whole frame');
      assert.equal(Math.round((t1 - t0) * rate), s.frames, 'duration is the frame count');
      if (prevEnd !== null) assert.equal(t0, prevEnd, 'starts where the last ended');
      prevEnd = t1;
    }
  });

  check(`${rate} Hz: with the speed assist, seams stay within one context frame`, () => {
    const segs = planSegments({ rate, totalFrames, loop: null, from: 0, until: totalFrames });
    for (const permille of [750, 900, 1250]) {
      let prev = null;
      for (const s of segs) {
        const t0 = ctxTimeOf(s.songFrame, 0, 1.0, rate, 48000, permille);
        const ideal = 1.0 + (s.songFrame * 1000) / (rate * permille);
        assert.ok(Math.abs(t0 - ideal) <= 1 / 48000, `${permille}: within a frame`);
        if (prev !== null) assert.ok(t0 > prev);
        prev = t0;
      }
    }
  });

  check(`${rate} Hz: loop_last_phrase repeats the last phrase seamlessly (RT-07)`, () => {
    const loop = { startFrame: totalFrames - 16 * rate, endFrame: totalFrames };
    const until = totalFrames + 3 * 16 * rate + 99;
    const segs = planSegments({ rate, totalFrames, loop, from: totalFrames - 30 * rate, until });
    let f = segs[0].songFrame;
    let seams = 0;
    for (const s of segs) {
      assert.equal(s.songFrame, f);
      assert.equal(s.audioFrame, audioFrameAt(s.songFrame, loop));
      assert.ok(s.audioFrame + s.frames <= loop.endFrame, 'never past the audio end');
      if (s.seam) {
        seams++;
        assert.equal(s.audioFrame, loop.startFrame);
        assert.equal((s.songFrame - loop.endFrame) % (16 * rate), 0);
      }
      f += s.frames;
    }
    assert.equal(f, until);
    assert.equal(seams, 4);
  });

  check(`${rate} Hz: µs and frames round-trip`, () => {
    for (let us = 0; us < 3_000_000; us += 977) {
      const f = usToFrame(us, rate);
      assert.ok(Math.abs(frameToUs(f, rate) - us) <= 1_000_000 / rate / 2 + 1);
    }
  });
}
console.log(`RT-03: ${checks} checks passed`);
