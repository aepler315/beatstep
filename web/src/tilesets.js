// Tileset import (11 sec 8): from a file, or from an https:// link downloaded within the size
// cap. A link from an index carries the package hash; a mismatch is a warning and the file is
// not used (TS-10). Packages are cached in IndexedDB by their sha256.
import { tileset_check, tileset_max_bytes } from '../pkg/mpe_wasm.js';

const DB = 'beatstep';
const STORE = 'tilesets';

function db() {
  return new Promise((resolve, reject) => {
    const r = indexedDB.open(DB, 1);
    r.onupgradeneeded = () => r.result.createObjectStore(STORE);
    r.onsuccess = () => resolve(r.result);
    r.onerror = () => reject(r.error);
  });
}

async function tx(mode, fn) {
  const d = await db();
  return new Promise((resolve, reject) => {
    const t = d.transaction(STORE, mode);
    const req = fn(t.objectStore(STORE));
    t.oncomplete = () => resolve(req && req.result);
    t.onerror = () => reject(t.error);
  });
}

/** The cache key for a hash with or without its `sha256:` prefix: the `package_sha256` form. */
export const cacheKey = (sha) => `sha256:${String(sha).replace(/^sha256:/, '')}`;
export const cached = (sha) => tx('readonly', (s) => s.get(cacheKey(sha)));
export const cache = (sha, bytes) => tx('readwrite', (s) => s.put(bytes, cacheKey(sha)));

/**
 * Validates and caches package bytes. Returns `{ ok, package_sha256, diagnostics, bytes }`, plus
 * `cache_warning` when a valid package could not be cached (no IndexedDB, over quota): the
 * package is still used, only not kept for next time.
 */
export async function accept(bytes, expectedSha = '') {
  const r = JSON.parse(tileset_check(bytes, expectedSha));
  if (!r.ok) return { ...r, bytes };
  try {
    await cache(r.package_sha256, bytes);
  } catch (err) {
    return { ...r, bytes, cache_warning: `not cached for next time (${(err && err.message) || err})` };
  }
  return { ...r, bytes };
}

/** Downloads `url` (https only) within the size cap, then `accept`s it. */
export async function fetchTileset(url, expectedSha = '') {
  if (!/^https:\/\//i.test(url)) throw new Error('Only https:// links are fetched.');
  if (expectedSha) {
    // A cache that cannot be read is a miss: the link is downloaded instead.
    const hit = await cached(expectedSha).catch(() => null);
    if (hit) return { ok: true, package_sha256: cacheKey(expectedSha), diagnostics: [], bytes: hit, from_cache: true };
  }
  const cap = tileset_max_bytes();
  const res = await fetch(url, { credentials: 'omit', redirect: 'follow' });
  if (!res.ok) throw new Error(`The link answered ${res.status}.`);
  const len = Number(res.headers.get('content-length') || 0);
  if (len > cap) throw new Error(`The package is larger than ${cap >> 20} MiB.`);
  const reader = res.body.getReader();
  const parts = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > cap) {
      reader.cancel();
      throw new Error(`The package is larger than ${cap >> 20} MiB.`);
    }
    parts.push(value);
  }
  const bytes = new Uint8Array(total);
  let o = 0;
  for (const p of parts) {
    bytes.set(p, o);
    o += p.length;
  }
  return accept(bytes, expectedSha);
}
