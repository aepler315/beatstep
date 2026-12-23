// Worker replies that come back after the player acted (web/src/epochs.js): the shell's song,
// generate and share flows as main.js runs them, against a worker that answers in order, as
// the real one does. Run: node tools/web/epochs.test.mjs
import assert from 'node:assert/strict';
import { Epochs } from '../../web/src/epochs.js';

/** A worker that answers each request in the order sent, when `run` is called. */
function fifoWorker() {
  const queue = [];
  let track = null; // the worker's loaded song, as in worker.js
  const handle = (m) => {
    if (m.type === 'analyze') track = m.name;
    if (m.type === 'generate') return { level: `level(${m.beats}, d${m.difficulty})` };
    if (m.type === 'share_import') return { level: `shared level ${m.share}`, beats: `${m.share} beats on ${track}` };
    return { beats: `${m.name} beats` };
  };
  return {
    ask: (m) => new Promise((resolve) => queue.push(() => resolve(handle(m)))),
    /** Answers the oldest request only. */
    async step() {
      if (queue.length) queue.shift()();
      await new Promise((r) => setImmediate(r));
    },
    /** Answers everything asked so far and what is asked while answering. */
    async run() {
      while (queue.length) {
        queue.shift()();
        await new Promise((r) => setImmediate(r));
      }
    },
  };
}

/** The shell's state and handlers, reduced to what decides which level and analysis are shown. */
function shell() {
  const w = fifoWorker();
  const epochs = new Epochs();
  // `shared`: a share that did not match the song, offered to play anyway
  const s = { song: null, level: null, shared: null, difficulty: 3, tileset: 'default', levelTileset: null, run: w.run, step: w.step };
  const generate = async () => {
    const current = epochs.generation();
    const tileset = s.tileset;
    const r = await w.ask({ type: 'generate', beats: s.song.beats, difficulty: s.difficulty });
    if (!current()) return;
    s.level = r.level;
    s.levelTileset = tileset;
  };
  s.useTileset = (t) => {
    epochs.tilesetChanged();
    s.level = null;
    s.tileset = t;
    return generate();
  };
  const useShared = (out) => {
    epochs.analysisChanged();
    s.song.beats = out.beats;
    s.level = out.level;
  };
  s.pickSong = async (name) => {
    s.shared = null;
    epochs.songPicked();
    s.analyzing = true;
    const r = await w.ask({ type: 'analyze', name });
    epochs.analysisChanged();
    s.analyzing = false;
    s.song = { name, beats: r.beats };
    await generate();
  };
  // main.js: Share is offered for a level of the song's own analysis, never while a new song
  // is being analysed (the worker already holds it)
  s.shareable = () => !!s.level && !s.analyzing && !s.level.startsWith('shared level');
  s.setDifficulty = (d) => {
    s.difficulty = d;
    return generate();
  };
  s.openShare = async (share) => {
    const current = epochs.shareOpened();
    const out = await w.ask({ type: 'share_import', share });
    if (!current()) return;
    if (share.startsWith('?')) s.shared = out; // not this song: offered to play anyway
    else useShared(out);
  };
  s.playAnyway = (out) => {
    epochs.shareOpened();
    useShared(out);
  };
  return s;
}

/** The level on screen was built from the analysis the song now has. */
function consistent(s) {
  if (s.level.startsWith('shared level')) assert.ok(s.song.beats.startsWith(s.level.slice('shared level '.length)), `${s.level} on ${s.song.beats}`);
  else assert.ok(s.level.startsWith(`level(${s.song.beats},`), `${s.level} on ${s.song.beats}`);
}

let checks = 0;
async function check(name, fn) {
  await fn();
  checks++;
  console.log(`ok ${name}`);
}

await check('a difficulty change while a share opens does not replace the shared level', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  assert.equal(s.level, 'level(a.wav beats, d3)');
  s.openShare('X');
  s.setDifficulty(5); // sent with a.wav's own beats, answered after the import
  await s.run();
  assert.equal(s.level, 'shared level X');
  assert.equal(s.song.beats, 'X beats on a.wav');
  consistent(s);
  // later changes rebuild from the shared analysis, as before
  s.setDifficulty(2);
  await s.run();
  assert.equal(s.level, 'level(X beats on a.wav, d2)');
});

await check('a difficulty change sent before the share opens is answered first', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  s.setDifficulty(4);
  s.openShare('X');
  await s.run();
  assert.equal(s.level, 'shared level X');
  consistent(s);
});

await check('a share still opening when a new song is picked is dropped', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  s.openShare('X'); // for a.wav
  s.pickSong('b.wav');
  await s.run();
  assert.equal(s.song.name, 'b.wav');
  assert.equal(s.level, 'level(b.wav beats, d3)');
  consistent(s);
  // nor is a.wav's share offered to play anyway on b.wav
  s.openShare('?Y'); // does not match a.wav
  s.pickSong('c.wav');
  await s.run();
  assert.equal(s.shared, null);
  assert.equal(s.level, 'level(c.wav beats, d3)');
});

await check('a share opened while a new song is analysed applies to that song', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  s.pickSong('b.wav');
  s.openShare('X'); // the worker imports it against b.wav, after analysing it
  await s.run();
  assert.equal(s.level, 'shared level X');
  assert.equal(s.song.beats, 'X beats on b.wav');
  consistent(s); // b.wav's own level, asked for before the import was answered, is dropped
});

await check('a level for the previous song never lands on a new one', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  s.pickSong('b.wav');
  s.setDifficulty(6); // sent with a.wav's beats while b.wav is analysed
  await s.run();
  assert.equal(s.level, 'level(b.wav beats, d6)');
  consistent(s);
});

await check('the newest share wins', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  s.openShare('X');
  s.openShare('Y');
  await s.run();
  assert.equal(s.level, 'shared level Y');
  consistent(s);
  // playing an earlier share anyway supersedes one still opening
  s.openShare('Z');
  s.playAnyway({ level: 'shared level W', beats: 'W beats on a.wav' });
  await s.run();
  assert.equal(s.level, 'shared level W');
  consistent(s);
});

await check('a level for the previous song does not come back while the next is analysed', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  // a.wav's level for d4 is still out when b.wav is picked; the worker answers it first
  s.setDifficulty(4);
  s.pickSong('b.wav');
  await s.step(); // a.wav's d4 level comes back while b.wav is analysed
  assert.equal(s.level, 'level(a.wav beats, d3)', 'dropped: the worker already holds b.wav');
  assert.ok(!s.shareable());
  await s.run();
  assert.equal(s.level, 'level(b.wav beats, d4)');
  assert.ok(s.shareable());
  consistent(s);
});

await check('a level built for the previous tileset never lands after a tileset change', async () => {
  const s = shell();
  s.pickSong('a.wav');
  await s.run();
  s.setDifficulty(4); // built with the default tileset's physics
  s.useTileset('B');
  await s.run();
  assert.equal(s.level, 'level(a.wav beats, d4)');
  assert.equal(s.levelTileset, 'B');
  // a tileset change drops the level at once; a level for it arrives with the next answer
  s.setDifficulty(2);
  s.useTileset('C');
  assert.equal(s.level, null);
  await s.run();
  assert.equal(s.levelTileset, 'C');
});

console.log(`${checks} checks passed`);
