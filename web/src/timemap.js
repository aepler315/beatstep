// Puts a recipient's copy of a song on a shared level's timeline (13 sec 6, 08 sec 5).
// A share import returns a time map from bundle samples to recipient samples, both at the
// canonical analysis rate: `offset` (a shift), `linear` (`s_bundle = a·s_recipient + c`) or
// `anchors` (piecewise linear through `[s_bundle, s_recipient]` pairs, for drift).

import { alignSong, MAX_PAD_SECONDS, MAX_READ_SECONDS } from './chunks.js';

export const SR = 22050; // canonical analysis rate

// Recipient sample for a bundle sample. Mirrors `TimelineMap::to_recipient` and
// `mpe_align::map`: inside the anchors it interpolates; past either end it extends the line
// through the end anchor and the anchor 8 places in.
export function toRecipient(map, s) {
  const a = map.anchors;
  if (map.kind === 'anchors' && a && a.length) {
    const n = a.length;
    if (n === 1) return a[0][1] + (s - a[0][0]);
    const lerp = (p, q) => (q[0] === p[0] ? p[1] : p[1] + ((s - p[0]) * (q[1] - p[1])) / (q[0] - p[0]));
    if (s <= a[0][0]) return lerp(a[0], a[Math.min(8, n - 1)]);
    if (s >= a[n - 1][0]) return lerp(a[n - 1 - Math.min(8, n - 1)], a[n - 1]);
    let lo = 0;
    let hi = n - 1; // a[lo][0] <= s < a[hi][0]
    while (hi - lo > 1) {
      const mid = (lo + hi) >> 1;
      if (a[mid][0] <= s) lo = mid;
      else hi = mid;
    }
    return lerp(a[lo], a[hi]);
  }
  return (s - map.c) / map.a;
}

// Puts `song` onto the bundle's timeline: a shift for an offset map (`alignSong`), linear
// interpolation through the map otherwise (`warpedReader`). The result keeps `song.rate`. A map
// is always computed against the decoded file, so every call starts again from the decoded
// audio (`song.read0`, `song.frames0`); an identity map restores it. Only the song's reader
// changes: the audio stays in the worker and is warped a range at a time as it plays
// (SPEC-NOTES 57l, 92b). `stop` ends whatever plays the song before its reader is replaced.
// Returns false, with `stop` not called and the song untouched, when the warped audio would
// be more than `MAX_PAD_SECONDS` longer than the decoded audio (a tampered map can ask for any
// length; SPEC-NOTES 83e).
export function warpAudio(song, map, stop = () => {}) {
  if (map.kind === 'identity') return alignSong(song, 0, SR, stop);
  if (map.kind === 'offset') return alignSong(song, map.offset_samples, SR, stop);
  const frames = song.frames0;
  const r = song.rate / SR;
  // bundle length: where the recipient's last sample lands
  const last = map.kind === 'anchors' ? bundleOf(map, frames / r) : map.a * (frames / r) + map.c;
  const n = Math.max(0, Math.round(last * r));
  if (!Number.isFinite(n) || n > frames + MAX_PAD_SECONDS * song.rate) return false;
  stop();
  song.read = warpedReader(song.read0, frames, song.channels, song.rate, map);
  song.frames = n;
  return true;
}

// Reads frames [from, from + n) of the decoded audio (`read0`, `frames0` frames) resampled
// through `map`: frame i is the decoded audio at `toRecipient(map, i / r) · r`, interpolated
// linearly, silence outside it. Each read asks `read0` for the decoded frames under the range
// only, and for at most `MAX_READ_SECONDS` of them: a range a stretched map spreads wider is
// read in halves.
export function warpedReader(read0, frames0, channels, rate, map) {
  const r = rate / SR;
  const span = MAX_READ_SECONDS * rate;
  const readRange = async (from, n) => {
    const out = Array.from({ length: channels }, () => new Float32Array(Math.max(0, n)));
    if (n <= 0) return out;
    const pos = new Float64Array(n);
    let lo = Infinity;
    let hi = -Infinity;
    for (let i = 0; i < n; i++) {
      const p = toRecipient(map, (from + i) / r) * r;
      pos[i] = p;
      if (p < lo) lo = p;
      if (p > hi) hi = p;
    }
    const a = Math.max(0, Math.floor(lo));
    const b = Math.min(frames0, Math.floor(hi) + 2);
    if (!(b > a)) return out;
    if (b - a > span && n > 1) {
      const h = n >> 1;
      const head = await readRange(from, h);
      for (let c = 0; c < channels; c++) out[c].set(head[c], 0);
      const rest = await readRange(from + h, n - h);
      for (let c = 0; c < channels; c++) out[c].set(rest[c], h);
      return out;
    }
    const src = await read0(a, b - a);
    for (let c = 0; c < channels; c++) {
      const ch = src[c];
      const o = out[c];
      for (let i = 0; i < n; i++) {
        const p = pos[i];
        const j = Math.floor(p);
        if (j >= 0 && j + 1 < frames0) {
          const f = p - j;
          o[i] = ch[j - a] * (1 - f) + ch[j + 1 - a] * f;
        }
      }
    }
    return out;
  };
  return readRange;
}

// Inverse of toRecipient for an anchor map (bisection; the map is increasing).
function bundleOf(map, sr) {
  let lo = -1e9;
  let hi = 1e10;
  for (let k = 0; k < 80; k++) {
    const mid = (lo + hi) / 2;
    if (toRecipient(map, mid) < sr) lo = mid;
    else hi = mid;
  }
  return lo;
}
