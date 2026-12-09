// Chunked playback planning (13 sec 2, 13 sec 5): pure integer frame arithmetic, so the
// seams between 20-second AudioBuffers are sample-exact (RT-03, tools/web/rt03-chunks.test.mjs).
//
// Song frames count game time at the track's sample rate; they keep rising past the end of the
// audio while the last phrase loops. Audio frames index the decoded PCM.

/** Frames per playback chunk: 20 s. */
export const CHUNK_SECONDS = 20;
/**
 * The most frames one read of the song's audio may ask the worker for: 30 s. The decoded audio
 * stays in the worker; the page only ever holds the pieces it is about to play (13 sec 2,
 * SPEC-NOTES 57l).
 */
export const MAX_READ_SECONDS = 30;
/** Crossfade at a loop seam: 50 ms. */
export const CROSSFADE_US = 50_000;

/**
 * @typedef {{ startFrame: number, endFrame: number }} Loop
 * @typedef {{ songFrame: number, audioFrame: number, frames: number, seam: boolean }} Segment
 *   `seam`: this segment starts at a loop seam (fade in; the previous one fades out).
 */

/** Song µs → song frame (nearest, ties up). */
export function usToFrame(us, rate) {
  return Math.floor((us * rate + 500_000) / 1_000_000);
}

/** Song frame → song µs (nearest). */
export function frameToUs(frame, rate) {
  return Math.floor((frame * 1_000_000 + Math.floor(rate / 2)) / rate);
}

/** Audio frame heard at song frame `f` (the frame itself before the loop's end). */
export function audioFrameAt(f, loop) {
  if (!loop || f < loop.endFrame) return f;
  const len = loop.endFrame - loop.startFrame;
  return loop.startFrame + ((f - loop.startFrame) % len);
}

/**
 * Segments to schedule from song frame `from` until song frame `until` (exclusive). Each one
 * lies inside one 20 s chunk of audio and does not cross a loop seam. Without a loop, nothing
 * is planned past `totalFrames`.
 * @param {{ rate: number, totalFrames: number, loop: Loop | null, from: number, until: number }} p
 * @returns {Segment[]}
 */
export function planSegments({ rate, totalFrames, loop, from, until }) {
  const chunk = CHUNK_SECONDS * rate;
  const out = [];
  let f = Math.max(0, from);
  const stop = loop ? until : Math.min(until, totalFrames);
  while (f < stop) {
    const a = audioFrameAt(f, loop);
    const seamAhead = loop ? (f < loop.endFrame ? loop.endFrame : f + (loop.endFrame - audioFrameAt(f, loop))) : Infinity;
    const chunkEnd = (Math.floor(a / chunk) + 1) * chunk;
    const n = Math.min(chunkEnd - a, seamAhead - f, stop - f, (loop ? loop.endFrame : totalFrames) - a);
    if (n <= 0) break;
    const seam = !!loop && f >= loop.endFrame && a === loop.startFrame;
    out.push({ songFrame: f, audioFrame: a, frames: n, seam });
    f += n;
  }
  return out;
}

/** The chunk index and frame range holding audio frame `a`. */
export function chunkOf(a, rate) {
  const chunk = CHUNK_SECONDS * rate;
  const k = Math.floor(a / chunk);
  return { index: k, from: k * chunk, frames: chunk };
}

/**
 * Context time (s) at which song frame `f` starts, given that song frame `anchorFrame` plays at
 * context time `anchorCtx` and playback runs at `ratePermille`. Returned as a whole number of
 * context frames divided by the context rate, so equal-rate seams land on exact frames.
 */
export function ctxTimeOf(f, anchorFrame, anchorCtx, rate, ctxRate, ratePermille = 1000) {
  const anchorCtxFrame = Math.round(anchorCtx * ctxRate);
  const df = f - anchorFrame;
  const ctxFrames = Math.round((df * ctxRate * 1000) / (rate * ratePermille));
  return (anchorCtxFrame + ctxFrames) / ctxRate;
}

/** Most silence an alignment may put in front of the audio: 20 min (SPEC-NOTES 83e). */
export const MAX_PAD_SECONDS = 20 * 60;

/**
 * The recipient's audio moved onto a share's timeline (`s_share = s + offset`, 07 sec 6):
 * `offsetSamples` at the canonical rate `sr` as a whole-frame shift at `rate`, positive to put
 * silence in front, negative to trim the start. `null` when the padding would be longer than
 * `MAX_PAD_SECONDS`.
 */
export function alignShift(offsetSamples, rate, sr) {
  const shift = Math.round((offsetSamples * rate) / sr);
  if (shift > MAX_PAD_SECONDS * rate) return null;
  return shift || 0;
}

/**
 * Reads the decoded audio (`read0`, `frames0` frames of `channels` channels) moved by `shift`
 * frames. Only the decoded frames under the range asked for are read, so neither the padding
 * nor the song is ever held whole (13 sec 2, SPEC-NOTES 57l). Past the end, silence.
 * @param {(from: number, n: number) => Float32Array[] | Promise<Float32Array[]>} read0
 */
export function shiftedReader(read0, frames0, channels, shift) {
  if (!shift) return read0;
  return async (from, n) => {
    const out = Array.from({ length: channels }, () => new Float32Array(n));
    const lo = Math.max(0, from - shift);
    const hi = Math.min(frames0, from + n - shift);
    if (hi > lo) {
      const got = await read0(lo, hi - lo);
      for (let c = 0; c < channels; c++) out[c].set(got[c].subarray(0, hi - lo), lo + shift - from);
    }
    return out;
  };
}

/**
 * Lines `song` (`{ read0, frames0, read, frames, rate, channels }`) up with a share. Always
 * from the decoded audio (`read0`), never from an earlier alignment, so opening shares again
 * does not shift twice; offset 0 restores it. `stop` ends whatever plays the song before its
 * reader is replaced. Returns false, with `stop` not called and the song untouched, when the
 * alignment is over the padding budget.
 */
export function alignSong(song, offsetSamples, sr, stop) {
  const shift = alignShift(offsetSamples, song.rate, sr);
  if (shift === null) return false;
  stop();
  song.read = shiftedReader(song.read0, song.frames0, song.channels, shift);
  song.frames = Math.max(0, song.frames0 + shift);
  return true;
}
