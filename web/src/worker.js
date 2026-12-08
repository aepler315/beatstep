// Analysis and generator worker (13 sec 1): decode, beats, stand-in structure, generation and
// verification run here so the main thread never blocks.
import init, { Track, stand_in_structure, generate_level } from '../pkg/mpe_wasm.js';

const ready = init();
let track = null;

self.onmessage = async (e) => {
  const m = e.data;
  try {
    await ready;
    if (m.type === 'analyze') {
      // Decode first: a file that does not decode leaves the loaded track as it was.
      const next = new Track(new Uint8Array(m.bytes), m.name);
      if (track) track.free();
      track = next;
      const beats = track.beats_json();
      const structure = stand_in_structure(beats);
      const rate = track.rate();
      const channels = track.channels();
      const frames = track.frames();
      const pcm = [];
      for (let c = 0; c < channels; c++) pcm.push(track.channel(c, 0, frames));
      self.postMessage(
        { id: m.id, ok: true, beats, structure, rate, channels, frames, pcm, diagnostics: track.diagnostics_json(), meta: track.meta_json() },
        pcm.map((p) => p.buffer),
      );
    } else if (m.type === 'generate') {
      const out = generate_level(m.beats, m.structure, new Uint8Array(m.tileset || []), m.difficulty, m.salt || 0);
      self.postMessage({ id: m.id, ok: true, out });
    }
  } catch (err) {
    self.postMessage({ id: m.id, ok: false, error: String(err && err.message ? err.message : err) });
  }
};
