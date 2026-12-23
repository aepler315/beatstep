// One step of the game loop (13 sec 3) with the resync (13 sec 3.2), and the input hand-off
// (13 sec 3.1), shared by the shell and its Node smoke test so both run the same calls.

/**
 * Steps `game` to context time `nowUs`. When the frame falls behind, pauses the timeline and the
 * audio, catches up, and resumes the audio from where it paused, unless the catch-up died or
 * reached the goal: then its result is returned with the timeline still paused, so a death found
 * while catching up takes the same fade and respawn as any other (13 sec 4).
 * @param {{ frame(ctxUs: number): number[], pause(ctxUs: number): number, catch_up(): number[], done(): boolean }} game
 * @param {number} nowUs context time in µs
 * @param {{ stop(): void, resume(songUs: number): void }} audio
 * @returns {number[]} `[steps, behind, died, count_in_tick, checkpoint_tick, goal]`
 */
export function stepFrame(game, nowUs, audio) {
  const r = game.frame(nowUs);
  if (!r[1]) return r;
  const s = game.pause(nowUs);
  audio.stop();
  const c = game.catch_up();
  if (!c[2] && !c[5] && !game.done()) audio.resume(s);
  return c;
}

/**
 * Hands a change of the held buttons, made at context time `ctxUs`, to the game (13 sec 3.1).
 * While the timeline is paused (page hidden, death fade) `heard_us` stays at the paused
 * position, so a change made then acts where play resumes instead of being lost.
 * @param {{ input(songUs: number, buttons: number): boolean, heard_us(ctxUs: number): number, done(): boolean }} game
 * @param {number} ctxUs context time in µs
 * @param {number} buttons
 * @returns {boolean} true when applied by rolling back
 */
export function applyInput(game, ctxUs, buttons) {
  if (game.done()) return false;
  return game.input(game.heard_us(ctxUs), buttons);
}

const SR = 22050; // canonical analysis rate: beat samples are at this rate

/**
 * Fractional beat index heard at song time `songUs`: beat `i` at `beats.beats[i]` samples (at
 * 22 050 Hz), extrapolated past the last beat by the last interval.
 * @param {{ beats: number[] }} beats
 * @param {number} songUs
 */
export function beatAt(beats, songUs) {
  const b = beats.beats;
  const s = (songUs * SR) / 1e6;
  let lo = 0;
  let hi = b.length - 1;
  if (!b.length || s < b[0]) return 0;
  while (lo < hi) {
    const m = (lo + hi + 1) >> 1;
    if (b[m] <= s) lo = m;
    else hi = m - 1;
  }
  const next = b[lo + 1] ?? b[lo] + (b[lo] - (b[lo - 1] ?? b[lo] - SR / 2));
  return lo + (s - b[lo]) / Math.max(1, next - b[lo]);
}

/** The first beat of each structure section, in section order (the first takes the pickup). */
export function sectionStartBeats(st) {
  const bars = st.bars || [];
  const phrases = st.phrases || [];
  return (st.sections || []).map((sec, i) => (i === 0 ? 0 : (bars[phrases[sec.start_phrase]?.start_bar]?.start_beat ?? 0)));
}

/** The section holding fractional beat `beat`, given each section's first beat. */
export function sectionAt(starts, beat) {
  let lo = 0;
  let hi = starts.length - 1;
  if (hi < 0) return 0;
  while (lo < hi) {
    const m = (lo + hi + 1) >> 1;
    if (starts[m] <= beat) lo = m;
    else hi = m - 1;
  }
  return lo;
}

/**
 * How bright the beat cue is at fractional beat `beat` on a grid of `div` times per beat: full
 * on every grid time, gone a third of the way to the next (12 sec 6). Half and quarter beat
 * sections are judged against their finer grid, so the cue flashes on it too (SPEC-NOTES 57q).
 */
export function cueLevel(beat, div = 1) {
  const d = Math.max(1, Math.floor(div) || 1);
  const phase = (((beat * d) % 1) + 1) % 1;
  return Math.max(0, 1 - phase * 3);
}

/**
 * A number kept in web storage when the browser allows it and in memory either way. Reading or
 * writing storage can throw (storage disabled by policy, a full quota); then the value lives on
 * in memory for this visit and `onFail` is told once (SPEC-NOTES 57i).
 */
export class StoredNumber {
  /**
   * @param {string} key
   * @param {() => Storage} storage returns the store; touching `localStorage` itself can throw
   * @param {(err: unknown) => void} onFail
   */
  constructor(key, storage, onFail = () => {}) {
    this.key = key;
    this.storage = storage;
    this.onFail = onFail;
    this.failed = false;
    this.mem = 0;
    try {
      this.mem = Number(storage().getItem(key) || 0) || 0;
    } catch (err) {
      this.fail(err);
    }
  }

  fail(err) {
    if (!this.failed) this.onFail(err);
    this.failed = true;
  }

  get value() {
    return this.mem;
  }

  set value(v) {
    this.mem = v;
    try {
      this.storage().setItem(this.key, String(v));
    } catch (err) {
      this.fail(err);
    }
  }
}

/**
 * `fn` deferred until `ready()` settles: an engine export called before `init()` finishes
 * throws, and an argument such as `accept(bytes)` is evaluated before a later `await ready`
 * inside the callee could help (SPEC-NOTES 57j). `ready` is a getter because boot starts after
 * the handlers are wired.
 */
export function afterBoot(ready, fn) {
  return async (...args) => {
    await ready();
    return fn(...args);
  };
}

/**
 * A play session's start-up on `ctx`, which can be ended from the moment it is made: Stop, the
 * tap test or another Play may come while the context resumes or the first audio is read
 * (SPEC-NOTES 57o, 57t). `cancel()` ends it once and returns whether this call did; before a
 * player is adopted it closes the context, after it finishes the player, which closes it.
 * `resume()` resolves to whether the session should go on: false once cancelled, also when the
 * close made the pending resume fail.
 */
export function startUp(ctx) {
  let cancelled = false;
  let player = null;
  const run = {
    cancelled: () => cancelled,
    adopt(p) {
      player = p;
    },
    cancel() {
      if (cancelled) return false;
      cancelled = true;
      if (player) player.finish(null);
      else Promise.resolve().then(() => ctx.close()).catch(() => {});
      return true;
    },
    async resume() {
      try {
        await ctx.resume();
      } catch (err) {
        if (cancelled) return false;
        throw err;
      }
      return !cancelled;
    },
  };
  return run;
}

/**
 * Starts a session's game at song time `s0`, heard from context time `atS` (seconds). On a
 * hidden page the game starts paused at `s0` and the audio is not started, as when the page is
 * hidden during play, so the song waits for Resume (13 sec 3.2, SPEC-NOTES 57w): browsers that
 * stop animation frames on hidden pages would otherwise play music with no game running.
 * Returns whether the audio started.
 */
export function begin(game, player, s0, atS, speedPermille, hidden) {
  game.start(atS * 1e6, s0);
  if (hidden) {
    game.pause(atS * 1e6);
    return false;
  }
  player.start(s0, atS, speedPermille);
  return true;
}

/**
 * What hiding the page pauses (13 sec 3.2): `'play'` while the song plays, `'respawn'` during a
 * death fade, whose count-in would otherwise start on its own on the hidden page
 * (SPEC-NOTES 57y), and `null` when nothing runs. Either pause waits for Resume.
 */
export function hiddenPause(game) {
  // A death found while rolling back can leave the session waiting for its respawn before the
  // next frame reports it, while the song still plays: that respawn is held too (SPEC-NOTES 57ak).
  if (game.waiting_for_respawn()) return 'respawn';
  if (game.playing()) return 'play';
  return null;
}

/**
 * `fn` that runs one call at a time: a call while one is still running is ignored and returns
 * `undefined`. `busy(true)` and `busy(false)` bracket each run, e.g. to disable a button.
 * Used for the tap test, which a second press would run twice over itself (SPEC-NOTES 57k).
 */
export function exclusive(fn, busy = () => {}) {
  let running = false;
  return async (...args) => {
    if (running) return undefined;
    running = true;
    busy(true);
    try {
      return await fn(...args);
    } finally {
      running = false;
      busy(false);
    }
  };
}

/**
 * Tracks which of a run of requests is the newest: each call starts one and returns a check
 * that stays true until a later call. Used for song picks, so a slow read or analysis of an
 * earlier file cannot replace a later one (SPEC-NOTES 57m), and for tileset picks, so a file or
 * URL that finishes loading after a later pick is not installed (SPEC-NOTES 57x).
 */
// The worker replaces its one track with every file it decodes, also one whose pick a later pick
// overtook (SPEC-NOTES 57s). A song analysed before that track revision can no longer be read.
export function trackReplaced(song, rev) {
  return !!song && Number.isInteger(rev) && rev > song.rev;
}

export function latest() {
  let n = 0;
  return () => {
    const mine = ++n;
    return () => mine === n;
  };
}

/**
 * True when an analysis failed only because the built-in decoder cannot read the file
 * (`ING_UNSUPPORTED`), so the browser may decode it instead (ING-05, SPEC-NOTES 57ad). `error`
 * is the worker's error text, a JSON object with `diagnostics` when the engine refused the file.
 */
export function wantsBrowserDecode(error) {
  try {
    const d = JSON.parse(error).diagnostics;
    return Array.isArray(d) && d.some((x) => x.code === 'ING_UNSUPPORTED');
  } catch {
    return false;
  }
}

/**
 * Decodes `bytes` with the browser into interleaved PCM at the context's rate, for the engine's
 * browser fallback (ING-05). `ctx` is any context with `decodeAudioData`, such as an
 * `OfflineAudioContext`; `bytes` stays usable, since the decoder gets a copy.
 */
export async function browserDecode(ctx, bytes) {
  const b = await ctx.decodeAudioData(bytes.slice(0));
  const ch = b.numberOfChannels;
  const n = b.length;
  const out = new Float32Array(n * ch);
  for (let c = 0; c < ch; c++) {
    const d = b.getChannelData(c);
    for (let i = 0; i < n; i++) out[i * ch + c] = d[i];
  }
  return { rate: b.sampleRate, channels: ch, interleaved: out };
}

/**
 * Warnings to show until the player dismisses them (SPEC-NOTES 57ah, 57aj): an analysis's (a
 * partial decode, a browser decode, low beat confidence) or a tileset's (physics that fell back
 * to the default, art that could not be read). Info notes are left out, and each code is listed
 * once. `diagnostics` is a list of diagnostics or the worker's JSON text of one.
 */
export function warningNotes(diagnostics) {
  let list = diagnostics;
  if (!Array.isArray(list)) {
    try {
      list = JSON.parse(diagnostics || '[]');
    } catch {
      return [];
    }
  }
  if (!Array.isArray(list)) return [];
  const seen = new Set();
  const out = [];
  for (const d of list) {
    if (!d || d.level === 'info' || seen.has(d.code)) continue;
    seen.add(d.code);
    out.push(String(d.message || d.code));
  }
  return out;
}

/**
 * Why a share cannot be opened yet, or `null` when it can: it is matched against the song the
 * worker holds, so it needs a song, and none still loading, which would leave the worker with
 * the previous song while the new one is read or decoded (SPEC-NOTES 83j).
 */
export function shareWait(song, analyzing) {
  if (analyzing) return 'Your song is still loading. Open the share again once it is ready.';
  if (!song) return 'Pick your copy of the song first, then open the share.';
  return null;
}
