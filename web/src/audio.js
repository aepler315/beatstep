// Gameplay audio (13 sec 2, 13 sec 5): the decoded PCM played as 20 s AudioBuffers created on
// demand and scheduled back to back with start(when, offset). The Game's timeline is the
// clock; this module only turns song time into scheduled sources.
import { planSegments, chunkOf, ctxTimeOf, usToFrame, CROSSFADE_US } from './chunks.js';

const LOOKAHEAD_S = 1.5;

export class Player {
  /**
   * @param {AudioContext} ctx
   * @param {{ rate: number, channels: number, frames: number, channel: (ch: number, from: number, n: number) => Float32Array }} pcm
   */
  constructor(ctx, pcm) {
    this.ctx = ctx;
    this.pcm = pcm;
    this.gain = ctx.createGain();
    this.gain.connect(ctx.destination);
    /** @type {Map<number, AudioBuffer>} */
    this.chunks = new Map();
    /** @type {AudioBufferSourceNode[]} */
    this.sources = [];
    /** @type {{ startFrame: number, endFrame: number } | null} */
    this.loop = null;
    this.anchor = null; // { frame, ctxTime, ratePermille }
    this.planned = 0; // song frame scheduled up to
    /** The latest loop seam's fade-in: its gain node and the context time it ends. */
    this.seamFade = null;
  }

  setLoop(startUs, endUs) {
    const r = this.pcm.rate;
    this.loop = { startFrame: usToFrame(startUs, r), endFrame: Math.min(usToFrame(endUs, r), this.pcm.frames) };
  }

  chunk(index) {
    let b = this.chunks.get(index);
    if (b) return b;
    const { from, frames } = chunkOf(index * 20 * this.pcm.rate, this.pcm.rate);
    const n = Math.max(0, Math.min(frames, this.pcm.frames - from));
    b = this.ctx.createBuffer(this.pcm.channels, Math.max(1, n), this.pcm.rate);
    for (let c = 0; c < this.pcm.channels; c++) b.copyToChannel(this.pcm.channel(c, from, n), c);
    // Keep the two chunks around the play position; older ones are rebuilt on demand.
    for (const k of this.chunks.keys()) if (Math.abs(k - index) > 2) this.chunks.delete(k);
    this.chunks.set(index, b);
    return b;
  }

  /** Song time `songUs` plays at context time `ctxTime` (s). */
  start(songUs, ctxTime, ratePermille = 1000) {
    this.stop();
    const frame = usToFrame(songUs, this.pcm.rate);
    this.anchor = { frame, ctxTime, ratePermille };
    this.planned = frame;
    this.pump();
  }

  /** Schedules what plays in the next 1.5 s. Call every frame. */
  pump() {
    const a = this.anchor;
    if (!a) return;
    const r = this.pcm.rate;
    const ahead = Math.ceil(((this.ctx.currentTime + LOOKAHEAD_S - a.ctxTime) * r * a.ratePermille) / 1000);
    const until = a.frame + Math.max(0, ahead);
    if (until <= this.planned) return;
    const segs = planSegments({ rate: r, totalFrames: this.pcm.frames, loop: this.loop, from: this.planned, until });
    const fade = CROSSFADE_US / 1e6;
    for (const s of segs) {
      const k = chunkOf(s.audioFrame, r);
      const buf = this.chunk(k.index);
      const src = this.ctx.createBufferSource();
      src.buffer = buf;
      src.playbackRate.value = a.ratePermille / 1000;
      let out = this.gain;
      const when = ctxTimeOf(s.songFrame, a.frame, a.ctxTime, r, this.ctx.sampleRate, a.ratePermille);
      if (s.seam) {
        // Fade the loop head in over 50 ms; the tail of the previous pass fades out below.
        const g = this.ctx.createGain();
        g.gain.setValueAtTime(0, when);
        g.gain.linearRampToValueAtTime(1, when + fade);
        g.connect(this.gain);
        out = g;
        this.fadeTail(when, fade);
        this.seamFade = { gain: g, end: when + fade };
      } else if (this.seamFade && when < this.seamFade.end) {
        // A batch ended inside the fade: the rest of the head keeps the same envelope instead
        // of jumping to full volume (13 sec 5, SPEC-NOTES 57f).
        out = this.seamFade.gain;
      }
      src.connect(out);
      src.start(Math.max(when, this.ctx.currentTime), (s.audioFrame - k.from) / r, s.frames / r);
      src.onended = () => {
        this.sources = this.sources.filter((x) => x !== src);
      };
      this.sources.push(src);
    }
    this.planned = until;
  }

  /** Plays the 50 ms after the loop end (if the song has any) fading out across the seam. */
  fadeTail(when, fade) {
    const r = this.pcm.rate;
    const from = this.loop.endFrame;
    const n = Math.min(Math.round(fade * r), this.pcm.frames - from);
    if (n <= 0) return;
    const b = this.ctx.createBuffer(this.pcm.channels, n, r);
    for (let c = 0; c < this.pcm.channels; c++) b.copyToChannel(this.pcm.channel(c, from, n), c);
    const g = this.ctx.createGain();
    g.gain.setValueAtTime(1, when);
    g.gain.linearRampToValueAtTime(0, when + fade);
    g.connect(this.gain);
    const src = this.ctx.createBufferSource();
    src.buffer = b;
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

  /** Fade out over `seconds` (death, 13 sec 4), then stop. */
  fadeOut(seconds) {
    const t = this.ctx.currentTime;
    this.gain.gain.cancelScheduledValues(t);
    this.gain.gain.setValueAtTime(this.gain.gain.value, t);
    this.gain.gain.linearRampToValueAtTime(0, t + seconds);
    setTimeout(() => {
      this.stop();
      this.gain.gain.cancelScheduledValues(this.ctx.currentTime);
      this.gain.gain.value = 1;
    }, seconds * 1000);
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
