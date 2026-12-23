// Gameplay audio (13 sec 2, 13 sec 5): the decoded PCM played as 20 s AudioBuffers created on
// demand and scheduled back to back with start(when, offset). The Game's timeline is the
// clock; this module only turns song time into scheduled sources. The decoded audio stays in
// the worker: the player reads the chunks it is about to play and keeps only those around the
// play position, so a long song is never held whole on the page (SPEC-NOTES 57l).
import { planSegments, chunkOf, ctxTimeOf, usToFrame, CHUNK_SECONDS, CROSSFADE_US } from './chunks.js';

const LOOKAHEAD_S = 1.5;
/** How far ahead of the play position chunks are read, so each is in place before it plays. */
export const PREFETCH_S = 10;

/**
 * Where the player gets the song's audio. `read(from, n)` gives frames `[from, from + n)` of
 * every channel (shorter past the end), as an array or a promise of one. A `channel(c, from, n)`
 * that returns one channel at once may stand in for it.
 * @typedef {{ rate: number, channels: number, frames: number,
 *   read?: (from: number, n: number) => Float32Array[] | Promise<Float32Array[]>,
 *   channel?: (ch: number, from: number, n: number) => Float32Array }} PcmSource
 */

/**
 * The loop tail from frames `[end - before, end + after)`: the `after` frames past the loop end,
 * then the frames before them mirrored back from the last one, `before + after` in all.
 */
export function tailFrames(chs, before, after) {
  if (!before) return chs;
  const n = before + after;
  return chs.map((src) => {
    const out = new Float32Array(n);
    out.set(src.subarray(before, n), 0);
    for (let j = 0; j < before; j++) out[after + j] = src[n - 1 - j] ?? 0;
    return out;
  });
}

export class Player {
  /**
   * @param {AudioContext} ctx
   * @param {PcmSource} pcm
   */
  constructor(ctx, pcm) {
    this.ctx = ctx;
    this.pcm = pcm;
    this.read = pcm.read
      ? (from, n) => pcm.read(from, n)
      : (from, n) => Array.from({ length: pcm.channels }, (_, c) => pcm.channel(c, from, n));
    this.gain = ctx.createGain();
    this.gain.connect(ctx.destination);
    /** @type {Map<number, AudioBuffer>} */
    this.chunks = new Map();
    /** Chunks being read: index → promise that settles once it is in `chunks` (or failed). */
    this.loading = new Map();
    /** Chunks whose read failed: not asked for again. */
    this.failed = new Set();
    /** Called with the error when a read fails. */
    this.onError = () => {};
    /** @type {AudioBufferSourceNode[]} */
    this.sources = [];
    /** @type {{ startFrame: number, endFrame: number } | null} */
    this.loop = null;
    /** The 50 ms after the loop end, faded out across each seam; read when the loop is set. */
    this.tail = null;
    this.tailLoad = null;
    this.anchor = null; // { frame, ctxTime, ratePermille }
    this.planned = 0; // song frame scheduled up to
    /** The latest loop seam's fade-in: its gain node and the context time it ends. */
    this.seamFade = null;
    this.closed = false;
  }

  setLoop(startUs, endUs) {
    const r = this.pcm.rate;
    this.loop = { startFrame: usToFrame(startUs, r), endFrame: Math.min(usToFrame(endUs, r), this.pcm.frames) };
    this.tail = null;
    // The outgoing side of the seam: the 50 ms after the loop end. A loop that ends at or near
    // the end of the track has fewer frames after it, so the rest is the audio before the end
    // played backwards, which meets the last frame without a jump and fades out like the song
    // would (13 sec 5, SPEC-NOTES 57p). Without it the pass ended at full volume while the head
    // faded in from silence.
    const end = this.loop.endFrame;
    const want = Math.round((CROSSFADE_US / 1e6) * r);
    const after = Math.max(0, Math.min(want, this.pcm.frames - end));
    const before = Math.min(want - after, end);
    const n = after + before;
    if (n <= 0) {
      this.tailLoad = null;
      return;
    }
    this.tailLoad = this.settle(this.read(end - before, n), (chs) => (this.tail = this.buffer(tailFrames(chs, before, after), n)));
  }

  /** Runs `use` on what `got` gives, now or when it arrives; failures go to onError. */
  settle(got, use, failed = () => {}) {
    const done = (chs) => {
      if (!this.closed) use(chs);
    };
    const fail = (err) => {
      failed();
      this.onError(err);
    };
    if (!got || typeof got.then !== 'function') {
      done(got);
      return null;
    }
    return got.then(done, fail);
  }

  buffer(chs, n) {
    const b = this.ctx.createBuffer(this.pcm.channels, Math.max(1, n), this.pcm.rate);
    for (let c = 0; c < this.pcm.channels; c++) b.copyToChannel(chs[c].subarray(0, n), c);
    return b;
  }

  /** Starts reading chunk `index` if it is not here or on its way. */
  request(index) {
    if (this.chunks.has(index) || this.loading.has(index) || this.failed.has(index)) return;
    const { from, frames } = chunkOf(index * CHUNK_SECONDS * this.pcm.rate, this.pcm.rate);
    const n = Math.max(0, Math.min(frames, this.pcm.frames - from));
    let arrivedLater = false;
    const p = this.settle(
      this.read(from, n),
      (chs) => {
        this.loading.delete(index);
        this.chunks.set(index, this.buffer(chs, n));
        // A chunk read at once is used by the pump that asked; one that arrives later goes on
        // from where that pump stopped.
        if (arrivedLater) this.pump();
      },
      () => {
        this.loading.delete(index);
        this.failed.add(index);
      },
    );
    arrivedLater = true;
    if (p) this.loading.set(index, p);
  }

  /** The chunk holding `index`, or null while it is being read (the read is started). */
  chunk(index) {
    this.request(index);
    return this.chunks.get(index) || null;
  }

  /** Chunk indices the song plays from song frame `from` for `seconds` (in song time). */
  chunksAhead(from, seconds) {
    const r = this.pcm.rate;
    const segs = planSegments({ rate: r, totalFrames: this.pcm.frames, loop: this.loop, from, until: from + Math.ceil(seconds * r) });
    return new Set(segs.map((s) => chunkOf(s.audioFrame, r).index));
  }

  /**
   * Reads what plays in the first seconds from song time `songUs`, and the loop's tail.
   * Resolves once they are in place, so `start` there plays at once.
   */
  async prepare(songUs) {
    const from = usToFrame(songUs, this.pcm.rate);
    for (const k of this.chunksAhead(from, LOOKAHEAD_S + 1)) this.request(k);
    await Promise.all([...this.loading.values(), this.tailLoad]);
  }

  /** Song time `songUs` plays at context time `ctxTime` (s). */
  start(songUs, ctxTime, ratePermille = 1000) {
    this.cancelFade();
    this.stop();
    const frame = usToFrame(songUs, this.pcm.rate);
    this.anchor = { frame, ctxTime, ratePermille };
    this.planned = frame;
    this.pump();
  }

  /**
   * Schedules what plays in the next 1.5 s, reads the chunks of the next 10 s and lets older
   * ones go. Call every frame. Scheduling stops at a chunk still being read; it goes on when
   * the chunk arrives, from the right point in it.
   */
  pump() {
    const a = this.anchor;
    if (!a || this.closed) return;
    const r = this.pcm.rate;
    const songFrameAt = (t) => a.frame + Math.max(0, Math.ceil(((t - a.ctxTime) * r * a.ratePermille) / 1000));
    const now = songFrameAt(this.ctx.currentTime);
    const keep = this.chunksAhead(Math.min(now, this.planned), PREFETCH_S);
    for (const k of keep) this.request(k);
    for (const k of this.chunks.keys()) if (!keep.has(k)) this.chunks.delete(k);
    const until = songFrameAt(this.ctx.currentTime + LOOKAHEAD_S);
    if (until <= this.planned) return;
    const segs = planSegments({ rate: r, totalFrames: this.pcm.frames, loop: this.loop, from: this.planned, until });
    const fade = CROSSFADE_US / 1e6;
    for (const s of segs) {
      const k = chunkOf(s.audioFrame, r);
      const buf = this.chunk(k.index);
      if (!buf) {
        // Not read yet: pick up from here when it arrives.
        this.planned = s.songFrame;
        return;
      }
      const when = ctxTimeOf(s.songFrame, a.frame, a.ctxTime, r, this.ctx.sampleRate, a.ratePermille);
      // A chunk that arrived late starts where the song is now, not where it should have been.
      const late = Math.max(0, Math.ceil(((this.ctx.currentTime - when) * r * a.ratePermille) / 1000));
      if (late >= s.frames) continue;
      const at = late ? ctxTimeOf(s.songFrame + late, a.frame, a.ctxTime, r, this.ctx.sampleRate, a.ratePermille) : when;
      const src = this.ctx.createBufferSource();
      src.buffer = buf;
      src.playbackRate.value = a.ratePermille / 1000;
      let out = this.gain;
      if (s.seam) {
        // Fade the loop head in over 50 ms; the tail of the previous pass fades out below.
        const g = this.ctx.createGain();
        g.gain.setValueAtTime(0, when);
        g.gain.linearRampToValueAtTime(1, when + fade);
        g.connect(this.gain);
        out = g;
        this.fadeTail(when, fade, a.ratePermille / 1000);
        this.seamFade = { gain: g, end: when + fade };
      } else if (this.seamFade && when < this.seamFade.end) {
        // A batch ended inside the fade: the rest of the head keeps the same envelope instead
        // of jumping to full volume (13 sec 5, SPEC-NOTES 57f).
        out = this.seamFade.gain;
      }
      src.connect(out);
      src.start(Math.max(at, this.ctx.currentTime), (s.audioFrame + late - k.from) / r, (s.frames - late) / r);
      src.onended = () => {
        this.sources = this.sources.filter((x) => x !== src);
      };
      this.sources.push(src);
    }
    this.planned = until;
  }

  /**
   * Plays the 50 ms after the loop end (if the song has any) fading out across the seam, at the
   * session's playback rate like the rest of the song (12 sec 6).
   */
  fadeTail(when, fade, rate) {
    if (!this.tail) return;
    const g = this.ctx.createGain();
    g.gain.setValueAtTime(1, when);
    g.gain.linearRampToValueAtTime(0, when + fade);
    g.connect(this.gain);
    const src = this.ctx.createBufferSource();
    src.buffer = this.tail;
    src.playbackRate.value = rate;
    src.connect(g);
    src.start(when);
    this.sources.push(src);
  }

  stop() {
    for (const s of this.sources) {
      try {
        s.stop();
      } catch {
        /* already stopped */
      }
    }
    this.sources = [];
    this.anchor = null;
    this.seamFade = null;
  }

  /**
   * Fade out over `seconds` (death, 13 sec 4), then stop. A `start` before the fade ends cancels
   * it, so the fade's stop never cuts the new playback (SPEC-NOTES 57aa).
   */
  fadeOut(seconds) {
    this.cancelFade();
    const t = this.ctx.currentTime;
    this.gain.gain.cancelScheduledValues(t);
    this.gain.gain.setValueAtTime(this.gain.gain.value, t);
    this.gain.gain.linearRampToValueAtTime(0, t + seconds);
    this.fadeTimer = setTimeout(() => {
      this.fadeTimer = null;
      this.stop();
      this.gain.gain.cancelScheduledValues(this.ctx.currentTime);
      this.gain.gain.value = 1;
    }, seconds * 1000);
  }

  /** Drops a pending fade and puts the volume back. */
  cancelFade() {
    if (!this.fadeTimer) return;
    clearTimeout(this.fadeTimer);
    this.fadeTimer = null;
    this.gain.gain.cancelScheduledValues(this.ctx.currentTime);
    this.gain.gain.value = 1;
  }

  /** A one-shot sound (tileset sfx). Resolves once it has played to its end. */
  async blip(bytes) {
    if (!bytes || !bytes.length) return;
    const b = await this.ctx.decodeAudioData(bytes.slice().buffer);
    const s = this.ctx.createBufferSource();
    s.buffer = b;
    s.connect(this.ctx.destination);
    const ended = new Promise((resolve) => {
      s.onended = resolve;
    });
    s.start();
    await ended;
  }

  /**
   * Ends the session's audio: stops the song now, plays `bytes` (the goal sound, 13 sec 5) if
   * given, and closes the context only once that sound has finished.
   */
  async finish(bytes) {
    this.stop();
    this.closed = true; // a chunk still on its way is not made into a buffer
    this.chunks.clear();
    try {
      await this.blip(bytes);
    } catch {
      /* a sound that does not decode is skipped */
    }
    try {
      await this.ctx.close();
    } catch {
      /* already closed */
    }
  }
}

/**
 * Context time (µs) at `performance.now()`-domain time `perfMs`, on the scheduling clock
 * (`currentTime`, where `start(when)` places sound): `ctx_position` in 12 sec 1, which the
 * Game's timeline turns into song time heard by subtracting `latencyUs` and the audio offset.
 * getOutputTimestamp gives the context time reaching the speakers, which already trails the
 * scheduling clock by the output latency, so that latency is added back here and subtracted
 * once, in the timeline. Pass the same `latencyUs` the Game was built with, so the two cancel.
 */
export function ctxUsAt(ctx, perfMs, latencyUs = outputLatencyUs(ctx)) {
  const ts = ctx.getOutputTimestamp ? ctx.getOutputTimestamp() : null;
  if (ts && ts.performanceTime) return (ts.contextTime + (perfMs - ts.performanceTime) / 1000) * 1e6 + latencyUs;
  return ctx.currentTime * 1e6 - (performance.now() - perfMs) * 1000;
}

/** Output latency in µs as the browser reports it (12 sec 1). */
export function outputLatencyUs(ctx) {
  return Math.round(((ctx.outputLatency || 0) + (ctx.baseLatency || 0)) * 1e6);
}
