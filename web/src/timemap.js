// Puts a recipient's copy of a song on a shared level's timeline (13 sec 6, 08 sec 5).
// A share import returns a time map from bundle samples to recipient samples, both at the
// canonical analysis rate: `offset` (a shift), `linear` (`s_bundle = a·s_recipient + c`) or
// `anchors` (piecewise linear through `[s_bundle, s_recipient]` pairs, for drift).

import { alignSong, MAX_PAD_SECONDS } from './chunks.js';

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

// Resamples `song` onto the bundle's timeline: a shift for an offset map (`alignSong`),
// linear interpolation through the map otherwise. The result keeps `song.rate`. A map is
// always computed against the decoded file, so every call starts again from the decoded PCM
// (`song.pcm0`, taken from `song.pcm` on the first call); an identity map restores it.
// `stop` ends whatever plays the song before its PCM is replaced. Returns false, with `stop`
// not called and the song untouched, when the warped audio would be more than
// `MAX_PAD_SECONDS` longer than the decoded audio (a tampered map can ask for any length;
// SPEC-NOTES 83e).
export function warpAudio(song, map, stop = () => {}) {
  if (!song.pcm0) song.pcm0 = song.pcm;
  if (map.kind === 'identity') return alignSong(song, 0, SR, stop);
  if (map.kind === 'offset') return alignSong(song, map.offset_samples, SR, stop);
  const src = song.pcm0;
  const frames = src[0].length;
  const r = song.rate / SR;
  // bundle length: where the recipient's last sample lands
  const last = map.kind === 'anchors' ? bundleOf(map, frames / r) : map.a * (frames / r) + map.c;
  const n = Math.max(0, Math.round(last * r));
  if (!Number.isFinite(n) || n > frames + MAX_PAD_SECONDS * song.rate) return false;
  const pcm = src.map((ch) => {
    const out = new Float32Array(n);
    for (let i = 0; i < n; i++) {
      const p = toRecipient(map, i / r) * r;
      const j = Math.floor(p);
      if (j >= 0 && j + 1 < ch.length) {
        const f = p - j;
        out[i] = ch[j] * (1 - f) + ch[j + 1] * f;
      }
    }
    return out;
  });
  stop();
  song.pcm = pcm;
  song.frames = n;
  return true;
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
