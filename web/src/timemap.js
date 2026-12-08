// Puts a recipient's copy of a song on a shared level's timeline (13 sec 6, 08 sec 5).
// A share import returns a time map from bundle samples to recipient samples, both at the
// canonical analysis rate: `offset` (a shift), `linear` (`s_bundle = a·s_recipient + c`) or
// `anchors` (piecewise linear through `[s_bundle, s_recipient]` pairs, for drift).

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

// Shifts `song.pcm` (one Float32Array per channel at `song.rate`) so that
// `s_share = s + offset`.
export function alignAudio(song, offsetSamples) {
  const shift = Math.round((offsetSamples * song.rate) / SR);
  if (!shift) return;
  song.pcm = song.pcm.map((ch) => {
    const out = new Float32Array(Math.max(0, ch.length + shift));
    if (shift > 0) out.set(ch, shift);
    else out.set(ch.subarray(-shift));
    return out;
  });
  song.frames = song.pcm[0].length;
}

// Resamples `song` onto the bundle's timeline: a shift for an offset map, linear
// interpolation through the map otherwise. The result keeps `song.rate`. A map is always
// computed against the decoded file, so every call starts again from the PCM the song had
// before its first warp (kept in `song.source`); an identity map restores it.
export function warpAudio(song, map) {
  if (!song.source) song.source = { pcm: song.pcm, frames: song.frames };
  song.pcm = song.source.pcm;
  song.frames = song.source.frames;
  if (map.kind === 'identity') return;
  if (map.kind === 'offset') {
    alignAudio(song, map.offset_samples);
    return;
  }
  const r = song.rate / SR;
  // bundle length: where the recipient's last sample lands
  const last = map.kind === 'anchors' ? bundleOf(map, song.frames / r) : map.a * (song.frames / r) + map.c;
  const n = Math.max(0, Math.round(last * r));
  song.pcm = song.pcm.map((ch) => {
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
  song.frames = song.pcm[0].length;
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
