// Las páginas se piden siempre a la red, para que quien vuelve vea la última versión. Los archivos
// de `/assets/` llevan un resumen en el nombre y no cambian: esos sí salen de la copia guardada.
const CACHE_NAME = 'cocinametu-offline-v3';

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) =>
        cache.addAll(
          ['/', '/manifest.webmanifest'].map((path) => new Request(path, { cache: 'reload' })),
        ),
      ),
  );
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;

  if (req.mode === 'navigate' && !url.pathname.startsWith('/descargas/')) {
    event.respondWith(
      // `no-cache`: el servidor anterior dejaba que el navegador guardase las páginas mucho tiempo.
      fetch(req, { cache: 'no-cache' })
        .then((resp) => {
          // Los enlaces de recetas (`/s/…`) llevan etiquetas propias: no se guardan como página común.
          if (resp.ok && !url.pathname.startsWith('/s/')) {
            const copy = resp.clone();
            event.waitUntil(caches.open(CACHE_NAME).then((cache) => cache.put('/', copy)));
          }
          return resp;
        })
        .catch(() => caches.match('/').then((page) => page ?? Response.error())),
    );
    return;
  }

  if (!url.pathname.startsWith('/assets/')) return;
  event.respondWith(
    caches.match(req).then(
      (cached) =>
        cached ??
        fetch(req).then((resp) => {
          if (resp.ok) {
            const copy = resp.clone();
            event.waitUntil(caches.open(CACHE_NAME).then((cache) => cache.put(req, copy)));
          }
          return resp;
        }),
    ),
  );
});
