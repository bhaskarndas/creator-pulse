// Minimal offline cache so the dashboard installs as an app; data is always fetched fresh.
const C = 'creator-pulse-v13';
const SHELL = ['./', 'index.html', 'style.css', 'app.js', 'auth.js', 'ai.js', 'trends.js', 'threads.js', 'studio.js', 'manifest.json', 'icon.svg', 'vendor/chart.umd.min.js'];
self.addEventListener('install', (e) => e.waitUntil(caches.open(C).then((c) => c.addAll(SHELL))));
self.addEventListener('activate', (e) => e.waitUntil(caches.keys().then((ks) => Promise.all(ks.filter((k) => k !== C).map((k) => caches.delete(k))))));
self.addEventListener('fetch', (e) => {
  const u = new URL(e.request.url);
  if (u.pathname.startsWith('/api/') || u.pathname.endsWith('data.json')) return; // network only
  e.respondWith(fetch(e.request).then((r) => { const copy = r.clone(); caches.open(C).then((c) => c.put(e.request, copy)); return r; }).catch(() => caches.match(e.request)));
});
