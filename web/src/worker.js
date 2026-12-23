// Analysis and generator worker (13 sec 1): decode, beats, structure, generation and
// verification run here so the main thread never blocks.
import init, { Track, generate_level } from '../pkg/mpe_wasm.js';
import { MAX_READ_SECONDS } from './chunks.js';
import { wantsBrowserDecode } from './frame.js';

const ready = init();
let track = null;
// Bumped with every decoded file: a read names the track it was planned against (SPEC-NOTES 57l).
let rev = 0;

self.onmessage = async (e) => {
  const m = e.data;
  try {
    await ready;
    if (m.type === 'analyze' || m.type === 'analyze_pcm') {
      // Decode first: a file that does not decode leaves the loaded track as it was. A file the
      // built-in decoder cannot read goes back with its bytes so the page can decode it in the
      // browser and send the audio as 'analyze_pcm' (ING-05, SPEC-NOTES 57ad).
      let next;
      try {
        next = m.type === 'analyze'
          ? new Track(new Uint8Array(m.bytes), m.name)
          : Track.from_browser_pcm(new Uint8Array(m.bytes), m.rate, m.channels, m.pcm);
      } catch (err) {
        const error = String(err && err.message ? err.message : err);
        if (m.type === 'analyze' && wantsBrowserDecode(error)) {
          self.postMessage({ id: m.id, ok: false, error, bytes: m.bytes }, [m.bytes]);
          return;
        }
        throw err;
      }
      if (track) track.free();
      track = next;
      rev += 1;
      const beats = track.beats_json();
      const structure = track.structure_json();
      // The decoded audio stays here: the page reads the pieces it plays with 'pcm' (13 sec 2).
      self.postMessage({ id: m.id, ok: true, rev, beats, structure, rate: track.rate(), channels: track.channels(), frames: track.frames(), diagnostics: track.diagnostics_json(), meta: track.meta_json() });
    } else if (m.type === 'pcm') {
      // Frames [from, from + n) of every channel, cut short at the end of the audio.
      if (!track || m.rev !== rev) throw new Error('that song is no longer loaded');
      const from = Number(m.from);
      const n = Number(m.n);
      if (!Number.isSafeInteger(from) || !Number.isSafeInteger(n) || from < 0 || n < 0 || n > MAX_READ_SECONDS * track.rate()) {
        throw new Error(`a read of ${m.n} frames from ${m.from} is out of range`);
      }
      const pcm = [];
      for (let c = 0; c < track.channels(); c++) pcm.push(track.channel(c, from, n));
      self.postMessage({ id: m.id, ok: true, pcm }, pcm.map((p) => p.buffer));
    } else if (m.type === 'generate') {
      const out = generate_level(m.beats, m.structure, new Uint8Array(m.tileset || []), m.difficulty, m.salt || 0);
      self.postMessage({ id: m.id, ok: true, out });
    } else if (m.type === 'share_export') {
      if (!track) throw new Error('no song is loaded');
      const bytes = track.share_export(m.level, new Uint8Array(m.tileset || []), m.tilesetUrl || '', m.difficulty, m.salt || 0, m.title || '');
      self.postMessage({ id: m.id, ok: true, bytes }, [bytes.buffer]);
    } else if (m.type === 'share_import') {
      if (!track) throw new Error('no song is loaded');
      const out = track.share_import(new Uint8Array(m.bytes));
      self.postMessage({ id: m.id, ok: true, out });
    }
  } catch (err) {
    self.postMessage({ id: m.id, ok: false, error: String(err && err.message ? err.message : err) });
  }
};
