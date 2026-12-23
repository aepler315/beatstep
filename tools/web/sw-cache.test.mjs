// The offline shell (13 sec 8) serves cached files first, so an install only picks up a new
// shell when web/sw.js itself changes. The cache name carries a digest of the shell's source
// files: any change to them fails this test until the name is updated, which makes browsers
// install the new shell. Run: node tools/web/sw-cache.test.mjs
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';

const web = new URL('../../web/', import.meta.url);
const sw = readFileSync(new URL('sw.js', web), 'utf8');
const cache = sw.match(/const CACHE = '([^']+)';/)?.[1];
const list = sw.match(/const SHELL = \[([\s\S]*?)\];/)?.[1];
assert.ok(cache && list, 'web/sw.js: CACHE or SHELL not found');
const shell = [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]);

// every source file of the shell is cached, or the app breaks offline
const sources = ['index.html', 'style.css', 'manifest.webmanifest', ...readdirSync(new URL('src/', web)).filter((f) => f.endsWith('.js')).map((f) => `src/${f}`)];
for (const f of sources) assert.ok(shell.includes(f), `web/sw.js does not cache ${f}`);

// pkg/ and assets/ are build outputs (not in git); './' is index.html again
const h = createHash('sha256');
for (const f of shell.filter((f) => f !== './' && !f.startsWith('pkg/') && !f.startsWith('assets/'))) {
  h.update(f).update('\0').update(readFileSync(new URL(f, web))).update('\0');
}
const want = `beatstep-shell-${h.digest('hex').slice(0, 12)}`;
assert.equal(cache, want, `the shell changed: set CACHE in web/sw.js to '${want}'`);

console.log('service worker cache name: ok');
