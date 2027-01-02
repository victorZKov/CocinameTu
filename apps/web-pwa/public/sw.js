// Las páginas se piden siempre a la red, para que quien vuelve vea la última versión. Los archivos
// de `/assets/` llevan un resumen en el nombre y no cambian: esos sí salen de la copia guardada.
const CACHE_NAME = 'cocinametu-offline-__SW_BUILD_HASH__';
const PRECACHE_URLS = /* __SW_PRECACHE_URLS__ */ ['/', '/manifest.webmanifest'];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) =>
        cache.addAll(
          PRECACHE_URLS.map((path) => new Request(path, { cache: 'reload' })),
        ),
      ),
  );
  self.skipWaiting();
});

// La primera versión de la web servía siempre la portada guardada. Quien la tenga abierta pasa a la nueva
// sin hacer nada: se recarga una vez.
const FIRST_CACHE = 'cocinametu-offline-v1';

async function activate() {
  const keys = await caches.keys();
  await Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key)));
  await self.clients.claim();
  if (!keys.includes(FIRST_CACHE)) return;
  const pages = await self.clients.matchAll({ type: 'window' });
  for (const page of pages) page.navigate(page.url).catch(() => undefined);
}

self.addEventListener('activate', (event) => {
  event.waitUntil(activate());
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;

  if (req.mode === 'navigate' && !url.pathname.startsWith('/descargas/')) {
    event.respondWith(
      fetch(req, { cache: 'no-cache' })
        .then((resp) => {
          // Los enlaces de recetas (`/s/…`) llevan etiquetas propias, y los de buzones (`/m/…`, `/b/…`) dirían en
          // qué buzón se entró: ninguno se guarda como página común.
          if (resp.ok && !/^\/[smb]\//.test(url.pathname)) {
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
