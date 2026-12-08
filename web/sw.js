// Offline app shell (13 sec 8): caches the shell, the engine and the default tileset. Nothing
// else goes over the network unless the player asks for it.
// The name carries a digest of the shell's source files (tools/web/sw-cache.test.mjs gives it), so
// a changed shell changes this file and installs replace the cache.
const CACHE = 'beatstep-shell-08a1f892ed20';
const SHELL = [
  './',
  'index.html',
  'style.css',
  'manifest.webmanifest',
  'src/main.js',
  'src/audio.js',
  'src/chunks.js',
  'src/input.js',
  'src/frame.js',
  'src/render.js',
  'src/calib.js',
  'src/worker.js',
  'src/tilesets.js',
  'src/timemap.js',
  'src/epochs.js',
  'pkg/mpe_wasm.js',
  'pkg/mpe_wasm_bg.wasm',
  'assets/default.mptiles',
];

self.addEventListener('install', (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL.map((u) => new Request(u, { cache: 'reload' })))).then(() => self.skipWaiting()));
});

self.addEventListener('activate', (e) => {
  e.waitUntil(
    caches.keys().then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k)))).then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url);
  if (url.origin !== location.origin || e.request.method !== 'GET') return;
  e.respondWith(caches.match(e.request).then((hit) => hit || fetch(e.request)));
});
