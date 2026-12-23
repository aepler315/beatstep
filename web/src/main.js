// The app shell (13): pick a song, analyse and generate in the worker, then play with the
// engine's runtime (mpe-runtime through the wasm Game) keeping music, physics and screen in
// step. Everything runs on the device.
import init, { Game, TilesetView, core_version } from '../pkg/mpe_wasm.js';
import { Player, ctxUsAt, outputLatencyUs } from './audio.js';
import { Controls } from './input.js';
import { StoredNumber, afterBoot, applyInput, beatAt, begin, browserDecode, hiddenPause, exclusive, latest, sectionAt, sectionStartBeats, startUp, stepFrame, shareWait, trackReplaced, wantsBrowserDecode, warningNotes } from './frame.js';
import { Renderer } from './render.js';
import { runTapTest } from './calib.js';
import { accept, fetchTileset } from './tilesets.js';
import { warpAudio } from './timemap.js';
import { MAX_PAD_SECONDS } from './chunks.js';
import { Epochs } from './epochs.js';

const $ = (id) => document.getElementById(id);
const SR = 22050; // canonical analysis rate: beat samples are at this rate

const state = {
  tileset: null, // package bytes
  defaultTileset: null, // the default tileset's bytes, whose art fills missing roles
  view: null,
  renderer: null,
  // { name, beats, structure, rate, channels, frames, read, frames0, read0, rev, imported }:
  // the worker keeps the audio (its track `rev`); `read0` reads the decoded frames (`frames0`
  // of them) and `read` the song as it plays, moved onto a share's timeline (SPEC-NOTES 57l)
  song: null,
  level: null, // { level, report, physics }
  tilesetUrl: '', // https:// address of a fetched tileset, kept in shares
  recipe: null, // { tileset, tilesetUrl, difficulty } the current level was generated with
  shared: null, // an imported share that did not match this file
  analyzing: false, // a picked song is being analysed: the worker holds it, the shell does not yet
  game: null,
  stopSession: null, // ends the running play session (loop, controls, audio)
};

// replies that come back after the song, its analysis or the share changed are dropped
const epochs = new Epochs();

const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
let nextId = 1;
const pending = new Map();
worker.onmessage = (e) => {
  const p = pending.get(e.data.id);
  pending.delete(e.data.id);
  if (p) (e.data.ok ? p.resolve : p.reject)(e.data);
};
function ask(msg, transfer = []) {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    worker.postMessage({ ...msg, id }, transfer);
  });
}

/** Reads frames of the worker's track `rev` (13 sec 2, SPEC-NOTES 57l). */
function trackReader(rev) {
  return (from, n) => ask({ type: 'pcm', from, n, rev }).then((r) => r.pcm);
}

function status(text) {
  $('status').textContent = text;
}

// Warnings about the loaded song, tileset and level stay up past later status lines until
// dismissed; a new song, tileset or level replaces its own (SPEC-NOTES 57ah, 57aj, 57al).
const notes = { song: [], tileset: [], level: [] };
function showNotes(kind, list) {
  notes[kind] = list;
  const all = [...notes.song, ...notes.tileset, ...notes.level];
  $('notelist').replaceChildren(...all.map((n) => Object.assign(document.createElement('li'), { textContent: n })));
  $('notes').hidden = all.length === 0;
}
$('notesclose').addEventListener('click', () => {
  notes.song = [];
  notes.tileset = [];
  showNotes('level', []);
});

/** Ends the running play session, if any, before the level or tileset it plays is replaced. */
function endSession() {
  if (state.stopSession) state.stopSession('');
}

// The audio offset outlives the visit only where the browser allows storage (SPEC-NOTES 57i).
const offset = new StoredNumber('mpe.audio_offset_us', () => localStorage, () =>
  status('This browser is not saving settings here, so the audio offset lasts until you close the page.'),
);
const settings = {
  get offsetUs() {
    return offset.value;
  },
  set offsetUs(v) {
    offset.value = v;
  },
};

// Generation and tileset changes wait for boot: until it ends there is no renderer, and the
// default tileset it installs would replace one picked meanwhile (SPEC-NOTES 57h).
let ready = null;
// The tileset import checks and the tap test call the engine directly, so they wait too.
const acceptTileset = afterBoot(() => ready, accept);
const fetchTilesetAfterBoot = afterBoot(() => ready, fetchTileset);
const tapTest = afterBoot(() => ready, runTapTest);

async function boot() {
  await init();
  $('version').textContent = core_version();
  try {
    // Installed only once the package opens: rejected bytes sent to generation would refuse
    // every level instead of falling back to the default physics (SPEC-NOTES 57f).
    const r = await fetch('assets/default.mptiles');
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    const bytes = new Uint8Array(await r.arrayBuffer());
    const view = new TilesetView(bytes);
    state.tileset = bytes;
    state.defaultTileset = bytes;
    state.view = view;
  } catch (err) {
    status(`The default tileset did not load (${err}); drawing plain shapes.`);
  }
  state.renderer = new Renderer($('screen'), state.view);
  await state.renderer.load();
  $('offset').textContent = `${Math.round(settings.offsetUs / 1000)} ms`;
  if ('serviceWorker' in navigator) navigator.serviceWorker.register('sw.js').catch(() => {});
}

// A song pick that a later pick overtook is dropped, however their reads finish (SPEC-NOTES 57m).
const pickSong = latest();
$('file').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  const current = pickSong();
  showNotes('song', []);
  status(`Analysing ${f.name}…`);
  playReady(false);
  $('share').disabled = true;
  $('sharedplay').hidden = true;
  state.shared = null;
  epochs.songPicked();
  state.analyzing = true;
  try {
    const bytes = await f.arrayBuffer();
    if (!current()) return; // a later pick is being read or analysed
    // The analysis replaces the worker's track, which a running session reads its audio from,
    // so that session ends first (SPEC-NOTES 57r).
    endSession();
    let r;
    try {
      r = await ask({ type: 'analyze', bytes, name: f.name }, [bytes]);
    } catch (err) {
      // The built-in decoder cannot read it (an Opus file, say): the browser decodes it and the
      // engine analyses that audio, labelled as browser-decoded (ING-05, SPEC-NOTES 57ad).
      if (!err || !err.bytes || !wantsBrowserDecode(err.error)) throw err;
      if (!current()) return;
      status(`Decoding ${f.name} in the browser…`);
      const pcm = await browserDecode(new OfflineAudioContext(1, 1, 48000), err.bytes);
      if (!current()) return;
      r = await ask(
        { type: 'analyze_pcm', bytes: err.bytes, name: f.name, rate: pcm.rate, channels: pcm.channels, pcm: pcm.interleaved },
        [err.bytes, pcm.interleaved.buffer],
      );
    }
    if (!current()) {
      // An overtaken pick that decoded still replaced the worker's track, so the song before it
      // has no audio left: it stops being playable in case the later pick fails (SPEC-NOTES 57s).
      if (trackReplaced(state.song, r.rev)) dropSong();
      return;
    }
    const beats = JSON.parse(r.beats);
    epochs.analysisChanged();
    // a level for the previous song may have come back meanwhile
    playReady(false);
    $('share').disabled = true;
    const read0 = trackReader(r.rev);
    state.song = { name: f.name, beats: r.beats, beatsV: beats, structure: r.structure, rate: r.rate, channels: r.channels, frames: r.frames, read: read0, frames0: r.frames, read0, rev: r.rev };
    const n = beats.beats.length;
    const bpm = n > 1 ? Math.round((60 * SR * (n - 1)) / (beats.beats[n - 1] - beats.beats[0])) : 0;
    // Warnings (a partial or browser decode, unsure beats) stay up past later status lines.
    showNotes('song', warningNotes(r.diagnostics));
    status(`${f.name}: ${n} beats, about ${bpm} BPM. Pick a difficulty and generate.`);
    state.analyzing = false;
    await generate();
  } catch (err) {
    if (current()) {
      state.analyzing = false;
      status(`That file could not be analysed: ${err.error || err}`);
    }
  }
});

// Play is offered when a level is ready and no tap test is running: the song and the game keys
// would play over the clicks and catch the taps (12 sec 5, SPEC-NOTES 57v).
let levelPlayable = false;
let calibrating = false;
function playReady(ready) {
  levelPlayable = ready;
  $('play').disabled = !levelPlayable || calibrating;
}

function dropSong() {
  epochs.analysisChanged(); // a level still being built for it is dropped
  state.song = null;
  state.level = null;
  state.recipe = null;
  playReady(false);
  $('share').disabled = true;
}

async function generate() {
  await ready;
  if (!state.song) return;
  const d = Number($('difficulty').value);
  status(`Generating difficulty ${d}…`);
  showNotes('level', []);
  const current = epochs.generation();
  // the recipe goes with the level: a tileset loaded while this is out must not end up in a
  // share of this level (its physics and rules would rebuild other terrain)
  const recipe = { tileset: state.tileset, tilesetUrl: state.tilesetUrl, difficulty: d };
  const r = await ask({ type: 'generate', beats: state.song.beats, structure: state.song.structure, tileset: state.tileset ? state.tileset.slice() : [], difficulty: d });
  // built from beats that are no longer the song's (a share's analysis was installed, or a new
  // song analysed, while it was out): its terrain would not match the beats and audio played
  if (!current()) return;
  const out = JSON.parse(r.out);
  if (!out.level) {
    status(`No level: ${JSON.stringify(out.diagnostics)}`);
    return;
  }
  endSession();
  state.level = out;
  state.recipe = recipe;
  showLevel(out);
}
$('difficulty').addEventListener('change', generate);

function showLevel(out) {
  const skinned = state.view ? JSON.parse(state.view.skin(JSON.stringify(out.level))) : null;
  state.renderer.setLevel(out.level, skinned ? skinned.skin : null, out.physics);
  const passed = out.report && out.report.passed;
  status(`Level ready (${out.level.actions.length} actions, ${passed ? 'verified' : 'verification failed'}). Press Play.`);
  // Warnings from building and skinning this level (dropped actions, decor left plain) stay up
  // beside the song's and tileset's until dismissed (SPEC-NOTES 57al).
  showNotes('level', [...warningNotes(out.diagnostics), ...warningNotes(skinned && skinned.diagnostics)].map((m) => `Level: ${m}`));
  playReady(true);
  // a level built from a share's analysis cannot be shared again: export would embed this
  // file's own analysis, and the level would not rebuild from it
  $('share').disabled = !!state.song.imported || !!state.analyzing;
}

// ---- level shares (13 sec 6): the file holds the analysis and the recipe, never audio ----

$('share').addEventListener('click', async () => {
  const { song, level, recipe } = state;
  // while a song is analysed the worker already holds it: an export now would pair its beats
  // with the previous song's level
  if (!song || !level || !recipe || song.imported || state.analyzing) return;
  try {
    const r = await ask({
      type: 'share_export',
      level: JSON.stringify(level.level),
      tileset: recipe.tileset ? recipe.tileset.slice() : [],
      tilesetUrl: recipe.tilesetUrl,
      difficulty: recipe.difficulty,
      title: song.name.replace(/\.[^.]*$/, ''),
    });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([r.bytes], { type: 'application/gzip' }));
    a.download = `${song.name.replace(/\.[^.]*$/, '')}.mpshare`;
    a.click();
    status(`Share saved (${Math.round(r.bytes.length / 1024)} KB). It holds no audio; the friend needs their own copy of the song.`);
  } catch (err) {
    status(`The share could not be made: ${err.error || err}`);
  }
});

// Moves the recipient's audio onto the sharer's timeline through the share's time map (07 sec 6,
// 08 sec 5; from the decoded audio each time, so an identity map restores it) and shows the
// shared level. The running session ends first: its loop and audio would go on with the old
// level on the new PCM. False, with nothing changed, when the map needs more padding than the
// budget.
function useShared(out, map) {
  if (!warpAudio(state.song, map, endSession)) return false;
  epochs.analysisChanged();
  state.song.beats = JSON.stringify(out.beats);
  state.song.beatsV = out.beats;
  state.song.structure = JSON.stringify(out.structure);
  state.song.imported = true;
  state.level = out;
  state.recipe = null;
  showLevel(out);
  return true;
}

$('sharefile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  e.target.value = '';
  if (!f) return;
  const wait = shareWait(state.song, state.analyzing);
  if (wait) {
    status(wait);
    return;
  }
  try {
    await ready; // the shared level needs the renderer boot makes
    const current = epochs.shareOpened();
    const bytes = await f.arrayBuffer();
    const r = await ask({ type: 'share_import', bytes }, [bytes]);
    // a newer song or share was picked while this one opened
    if (!current()) return;
    const out = JSON.parse(r.out);
    const warn = (out.diagnostics || []).filter((d) => d.level !== 'info');
    if (!out.level) {
      status(`The shared level could not be rebuilt: ${warn.map((d) => d.code).join(', ')}`);
      return;
    }
    const title = out.title ? `"${out.title}"` : 'The shared level';
    if (out.options && out.options.includes('play_anyway')) {
      state.shared = out;
      $('sharedplay').hidden = false;
      status(`${title}: this file does not seem to be the shared song, so your own level stays. You can play the shared level anyway.`);
      return;
    }
    if (!useShared(out, out.map)) {
      state.shared = out;
      $('sharedplay').hidden = false;
      status(`${title}: lining your file up with it would need more than ${MAX_PAD_SECONDS / 60} minutes of added silence, so your own level stays. You can play the shared level anyway.`);
      return;
    }
    // this import supersedes an earlier one that did not match
    state.shared = null;
    $('sharedplay').hidden = true;
    const notes = warn.map((d) => d.message).join(' ');
    status(`${title} loaded and lined up with your file${notes ? `. ${notes}` : ''}. Press Play.`);
  } catch (err) {
    status(`That share could not be opened: ${err.error || err}`);
  }
});
$('sharedplay').addEventListener('click', () => {
  if (!state.shared) return;
  epochs.shareOpened();
  useShared(state.shared, { kind: 'identity' }); // play anyway: identity map (13 sec 6.2)
  state.shared = null;
  $('sharedplay').hidden = true;
  status('Playing the shared level on your file; it may not line up with the music.');
});

// ---- play ----

function phraseStartsUs(beats, st) {
  const b = beats.beats;
  const bars = st.bars || [];
  return (st.phrases || [])
    .map((p) => bars[p.start_bar])
    .filter(Boolean)
    .map((bar) => Math.round((b[Math.min(bar.start_beat, b.length - 1)] * 1e6) / SR));
}

async function play() {
  const { song, level } = state;
  if (!song || !level || calibrating) return;
  // End the previous session (or a Play still starting) first, so its loop, controls and audio
  // stop before its Game is freed.
  endSession();
  let ctx;
  try {
    ctx = new AudioContext({ sampleRate: song.rate, latencyHint: 'interactive' });
  } catch {
    ctx = new AudioContext({ latencyHint: 'interactive' });
  }
  // The session can be ended from here on, also while the context resumes and the first audio
  // is read: Stop, the tap test or another Play end it, and it does not start afterwards
  // (SPEC-NOTES 57o, 57t).
  const run = startUp(ctx);
  const cancel = (why) => {
    if (run.cancel()) $('stop').onclick = null;
    if (why) status(why);
  };
  state.stopSession = cancel;
  $('stop').onclick = () => cancel('Stopped.');
  try {
    if (!(await run.resume())) return;
  } catch (err) {
    cancel(`The audio did not start: ${err.message || err}`);
    return;
  }
  if (state.song !== song || state.level !== level) {
    // Another song or level took over while the context resumed.
    cancel('');
    return;
  }
  // The previous session ended before this one started; its Game is freed now.
  if (state.game) state.game.free();
  state.game = null;
  const assists = {
    speed_permille: Number($('speed').value),
    beat_cue: $('cue').checked,
    auto_jump: $('autojump').checked,
    wide_windows: $('wide').checked,
  };
  // One latency for the whole session: the Game subtracts it from every context time, and
  // ctxUsAt adds it back on the output-timestamp path (12 sec 1), so the two must agree. The
  // audio offset is context time too: the Game takes both off before the practice speed maps
  // context time to song time (SPEC-NOTES 57d).
  const latencyUs = outputLatencyUs(ctx);
  const ctxNow = (perfMs) => ctxUsAt(ctx, perfMs, latencyUs);
  const heardOffset = latencyUs + settings.offsetUs;
  const game = new Game(JSON.stringify(level.level), song.beats, JSON.stringify(level.physics), JSON.stringify(assists), heardOffset);
  state.game = game;
  // The song's audio is read from the worker a chunk at a time (13 sec 2, SPEC-NOTES 57l).
  const pcm = { rate: song.rate, channels: song.channels, frames: song.frames, read: song.read };
  const player = new Player(ctx, pcm);
  run.adopt(player);
  player.onError = (err) => status(`The song's audio could not be read: ${err.error || err}`);
  const endUs = Math.floor((song.frames * 1e6) / song.rate);
  const structure = JSON.parse(song.structure);
  const starts = phraseStartsUs(song.beatsV, structure);
  // The beat cue flashes on the grid each section is judged against (12 sec 6).
  const sectionBeats = sectionStartBeats(structure);
  const loopStart = [...starts].reverse().find((s) => s < endUs && endUs - s >= 4_000_000) ?? Math.max(0, endUs - 8_000_000);
  if (game.set_loop(loopStart, endUs)) player.setLoop(loopStart, endUs);

  const s0 = game.start_song_us();
  // The first seconds are read before play starts, so the song does not start late; the
  // session can still be ended meanwhile (SPEC-NOTES 57o).
  await player.prepare(s0);
  if (run.cancelled()) return;
  if (state.game !== game || state.song !== song || state.level !== level) {
    // Another song or level took over while the audio was read.
    cancel('');
    return;
  }
  const lead = 0.15;
  const startAt = ctx.currentTime + lead;
  // A page hidden while the first audio was read starts paused, as one hidden during play
  // does: the song waits for Resume (13 sec 3.2, SPEC-NOTES 57w).
  const startedPaused = !begin(game, player, s0, startAt, assists.speed_permille, document.hidden);

  // A change made while paused (page hidden) acts where play resumes (frame.js).
  const controls = new Controls((buttons, tMs) => applyInput(game, ctxNow(tMs), buttons), {
    oneButton: $('onebutton').checked,
  });
  controls.attach($('screen'));
  // One-button mode holds right from the first tick (13 sec 9), before any input event.
  const held = controls.held();
  if (held) game.input(s0, held);
  let fadeUntil = 0;
  let deathAt = 0;
  let running = true;

  // `finale`: the goal sound, played to its end before the context closes (13 sec 5).
  const stop = (why, finale = null) => {
    if (running) {
      running = false;
      controls.detach();
      player.finish(finale);
      document.onvisibilitychange = null;
      $('resume').onclick = null;
      $('stop').onclick = null;
      $('resume').disabled = true;
    }
    if (why) status(why);
  };
  state.stopSession = stop;

  // A page hidden during a death fade holds the count-in until Resume, as a page hidden during
  // play holds the song (13 sec 3.2, SPEC-NOTES 57y).
  let respawnHeld = false;
  document.onvisibilitychange = () => {
    if (!document.hidden) return;
    const what = hiddenPause(game);
    if (what === 'play') {
      game.pause(ctxNow(performance.now()));
      player.stop();
    } else if (what === 'respawn') {
      // The respawn waits for Resume; the song stops now if it was still playing (a death found
      // while rolling back), and the next frame still fades and counts the death.
      respawnHeld = true;
      player.stop();
    } else {
      return;
    }
    status('Paused. Press Resume.');
    $('resume').disabled = false;
  };
  $('resume').onclick = () => {
    const at = ctx.currentTime + 0.1;
    if (respawnHeld) {
      // The frame loop counts in once the death fade is over, as it does on a visible page
      // (13 sec 4, SPEC-NOTES 57aa).
      respawnHeld = false;
    } else {
      const s = game.pause(ctxNow(performance.now()));
      game.start(at * 1e6, s);
      player.start(s, at, assists.speed_permille);
    }
    $('resume').disabled = true;
    status('');
  };
  $('stop').onclick = () => stop('Stopped.');

  const tick = () => {
    if (!running) return;
    controls.pollGamepads();
    const now = ctxNow(performance.now());
    if (game.playing()) {
      // Behind by more than 60 ticks (13 sec 3.2): pause, catch up, resume in step. A death
      // or the goal reached while catching up comes back in `r` and is handled below.
      const r = stepFrame(game, now, {
        stop: () => player.stop(),
        resume: (s) => {
          const at = ctx.currentTime + 0.05;
          game.start(at * 1e6, s);
          player.start(s, at, assists.speed_permille);
        },
      });
      if (r[2]) {
        // Death (13 sec 4): fade 300 ms, then count in from a bar before the checkpoint.
        player.fadeOut(0.3);
        deathAt = performance.now();
        fadeUntil = deathAt + 300;
        game.pause(now);
      }
      if (r[5] || game.done()) {
        const rep = JSON.parse(game.report());
        showReport(rep, game.replay());
        stop(`Cleared: grade ${rep.grade}.`, state.view ? state.view.sfx('goal') : null);
        return;
      }
    } else if (game.waiting_for_respawn() && !respawnHeld && performance.now() >= fadeUntil) {
      const at = ctx.currentTime + 0.05;
      const s = game.respawn(at * 1e6);
      player.start(s, at, assists.speed_permille);
    }
    player.pump();
    // Draw the moment the player will hear when the frame reaches the screen (12 sec 5): the
    // player and camera come from the state at heard + visual offset, a kept snapshot or a
    // discarded prediction, so the offset never touches the simulation or judging.
    const visualUs = Number($('visual').value) * 1000 || 0;
    const shown = game.heard_us(now) + visualUs;
    const fade = game.waiting_for_respawn() ? (performance.now() - deathAt) / 300 : 0;
    // The beat cue and beat animations follow the audio, which repeats the last phrase past
    // the song's end; simulation and judging keep song time (SPEC-NOTES 57h).
    const heardBeat = beatAt(song.beatsV, game.audio_us(shown));
    // The cue's grid is the one the next press is judged on: the section of the platform the
    // player stands on, else the section playing; its phase follows the heard beat (SPEC-NOTES 57ag).
    const cueDiv = assists.beat_cue ? game.grid_div(game.cue_section(sectionAt(sectionBeats, heardBeat))) : 1;
    state.renderer.draw(game.visual_body(now, visualUs), heardBeat, shown, { fade, cue: assists.beat_cue, cueDiv });
    $('hud').textContent = `deaths ${game.body()[8]}`;
    requestAnimationFrame(tick);
  };
  $('resume').disabled = !startedPaused;
  status(startedPaused ? 'Paused. Press Resume.' : '');
  requestAnimationFrame(tick);
}
$('play').addEventListener('click', play);

function showReport(rep, replay) {
  const c = rep.counts || {};
  $('report').hidden = false;
  $('grade').textContent = rep.grade;
  $('summary').textContent = `score ${rep.score}, accuracy ${(rep.accuracy_permille / 10).toFixed(1)} %, perfect ${c.perfect ?? 0}, great ${c.great ?? 0}, good ${c.good ?? 0}, off ${c.off ?? 0}, missed ${c.missed ?? 0}, deaths ${rep.deaths}`;
  const blob = new Blob([replay], { type: 'application/json' });
  $('replay').href = URL.createObjectURL(blob);
}

// Only the newest tileset pick is installed: a file or URL read that finishes after a later
// pick is dropped (SPEC-NOTES 57x).
const pickTileset = latest();

// `url`: the https:// address it was fetched from, kept in shares ('' for a file). `current`:
// whether this is still the newest pick.
async function useTileset(r, url, current) {
  await ready;
  if (!current()) return;
  const warn = (r.diagnostics || []).filter((d) => d.level !== 'info').map((d) => d.code);
  if (!r.ok) {
    status(`That tileset was not used: ${warn.join(', ') || 'it did not load'}.`);
    return;
  }
  endSession();
  // The old level belongs to the old renderer and physics: nothing to play until the new
  // tileset's level arrives, and a level still being built for the old one is dropped.
  playReady(false);
  state.level = null;
  epochs.tilesetChanged();
  if (state.view) state.view.free();
  state.tileset = r.bytes;
  state.tilesetUrl = url;
  state.view = new TilesetView(r.bytes);
  // the default art draws solid, one-way and hazard cells this tileset has no tile for (11 sec 8),
  // as in a shared level with hazards on a tileset that allows none
  if (state.defaultTileset) state.view.fill_missing_roles(state.defaultTileset);
  const renderer = new Renderer($('screen'), state.view);
  state.renderer = renderer;
  await renderer.load();
  // A later pick that installed meanwhile generates for itself. One that is still loading, or
  // that failed, leaves this tileset in place, so its level is generated (SPEC-NOTES 57z).
  if (state.renderer !== renderer) return;
  status(`Tileset loaded${warn.length ? ` with warnings: ${warn.join(', ')}` : ''}${r.cache_warning ? `; ${r.cache_warning}` : ''}.`);
  // Generating overwrites the status line, so the tileset's warnings also stay in the notes.
  showNotes('tileset', [...warningNotes(r.diagnostics).map((m) => `Tileset: ${m}`), ...(r.cache_warning ? [`Tileset: ${r.cache_warning}`] : [])]);
  if (state.song) await generate();
}
$('tsfile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  const current = pickTileset();
  try {
    await useTileset(await acceptTileset(new Uint8Array(await f.arrayBuffer())), '', current);
  } catch (err) {
    if (current()) status(`Could not read the tileset: ${err.message || err}`);
  }
});
$('tsfetch').addEventListener('click', async () => {
  const current = pickTileset();
  try {
    const url = $('tsurl').value.trim();
    await useTileset(await fetchTilesetAfterBoot(url), url, current);
  } catch (err) {
    if (current()) status(`Could not fetch the tileset: ${err.message || err}`);
  }
});

// One tap test at a time: the button is off while it runs, and a press meanwhile is ignored.
const calibrate = exclusive(
  async () => {
    // The song and the game keys would play over the clicks and catch the taps, and the game
    // keeps the offset it started with: the session ends first (SPEC-NOTES 57k).
    endSession();
    const ctx = new AudioContext({ latencyHint: 'interactive' });
    try {
      await ctx.resume();
      status('Tap along with the 16 clicks (any key or the screen).');
      const r = await tapTest(ctx, (n) => status(`Tap along… ${n}`));
      if (r.try_again) status(`Those taps were too uneven (${r.used} usable). Try again.`);
      else {
        settings.offsetUs = r.offset_us;
        $('offset').textContent = `${Math.round(r.offset_us / 1000)} ms`;
        status(`Audio offset set to ${Math.round(r.offset_us / 1000)} ms from ${r.used} taps.`);
      }
    } catch (err) {
      status(`The tap test did not run: ${err.message || err}`);
    } finally {
      ctx.close();
    }
  },
  (busy) => {
    $('taptest').disabled = busy;
    calibrating = busy;
    playReady(levelPlayable);
  },
);
$('taptest').addEventListener('click', () => calibrate());

ready = boot();
ready.catch((err) => status(`The engine did not start: ${err.message || err}`));
