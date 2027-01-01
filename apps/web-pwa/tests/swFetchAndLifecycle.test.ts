import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it, vi } from 'vitest';

const ORIGIN = 'https://cocinametu.es';
const SW_PATH = path.resolve(import.meta.dirname, '../public/sw.js');

interface FakeRequestInit {
  method?: string;
  mode?: string;
  cache?: string;
}

class FakeRequest {
  readonly url: string;
  readonly method: string;
  readonly mode: string;
  readonly cache: string | undefined;

  constructor(input: string | FakeRequest, init: FakeRequestInit = {}) {
    const rawUrl = typeof input === 'string' ? input : input.url;
    this.url = new URL(rawUrl, ORIGIN).toString();
    this.method = (init.method ?? (typeof input === 'string' ? 'GET' : input.method)).toUpperCase();
    this.mode = init.mode ?? (typeof input === 'string' ? 'cors' : input.mode);
    this.cache = init.cache;
  }
}

function cacheKeyOf(reqOrUrl: string | { url: string }): string {
  return typeof reqOrUrl === 'string' ? reqOrUrl : reqOrUrl.url;
}

function createSwHarness(options: {
  initialCaches?: Record<string, Record<string, Response>>;
  fetchImpl?: (input: string | FakeRequest, init?: RequestInit) => Promise<Response>;
} = {}) {
  const store = new Map<string, Map<string, Response>>();
  for (const [cacheName, entries] of Object.entries(options.initialCaches ?? {})) {
    const map = new Map<string, Response>();
    for (const [k, v] of Object.entries(entries)) {
      map.set(k, v);
    }
    store.set(cacheName, map);
  }

  const putCalls: Array<{ cacheName: string; key: string }> = [];
  const deleteCalls: string[] = [];
  const openCalls: string[] = [];

  const getOrCreateBucket = (cacheName: string): Map<string, Response> => {
    let bucket = store.get(cacheName);
    if (!bucket) {
      bucket = new Map();
      store.set(cacheName, bucket);
    }
    return bucket;
  };

  const caches = {
    open: vi.fn(async (cacheName: string) => {
      openCalls.push(cacheName);
      const bucket = getOrCreateBucket(cacheName);
      return {
        put: vi.fn(async (reqOrUrl: string | { url: string }, resp: Response) => {
          const key = cacheKeyOf(reqOrUrl);
          putCalls.push({ cacheName, key });
          bucket.set(key, resp);
        }),
        addAll: vi.fn(async (reqs: Array<string | { url: string }>) => {
          for (const req of reqs) {
            const key = cacheKeyOf(req);
            putCalls.push({ cacheName, key });
            bucket.set(key, new Response(`precached:${key}`, { status: 200 }));
          }
        }),
        match: vi.fn(async (reqOrUrl: string | { url: string }) => {
          const key = cacheKeyOf(reqOrUrl);
          return bucket.get(key)?.clone();
        }),
      };
    }),
    keys: vi.fn(async () => [...store.keys()]),
    delete: vi.fn(async (cacheName: string) => {
      deleteCalls.push(cacheName);
      return store.delete(cacheName);
    }),
    match: vi.fn(async (reqOrUrl: string | { url: string }) => {
      const key = cacheKeyOf(reqOrUrl);
      for (const bucket of store.values()) {
        const hit = bucket.get(key);
        if (hit) return hit.clone();
      }
      return undefined;
    }),
  };

  const listeners = new Map<string, Array<(event: unknown) => void>>();
  const skipWaiting = vi.fn(async () => undefined);
  const clientsClaim = vi.fn(async () => undefined);
  const clientsMatchAll = vi.fn(async () => [] as Array<{ url: string; navigate: (u: string) => Promise<unknown> }>);

  const selfDouble = {
    location: { origin: ORIGIN, href: `${ORIGIN}/` },
    addEventListener: vi.fn((type: string, listener: (event: unknown) => void) => {
      const list = listeners.get(type) ?? [];
      list.push(listener);
      listeners.set(type, list);
    }),
    skipWaiting,
    clients: {
      claim: clientsClaim,
      matchAll: clientsMatchAll,
    },
  };

  const fetchMock = vi.fn(
    options.fetchImpl ??
      (async () => new Response('<html>ok</html>', { status: 200, headers: { 'content-type': 'text/html' } })),
  );

  const swSource = fs.readFileSync(SW_PATH, 'utf8');
  const expectedCacheNameMatch = /const CACHE_NAME = '([^']+)';/.exec(swSource);
  if (!expectedCacheNameMatch?.[1]) {
    throw new Error('Could not read CACHE_NAME from sw.js');
  }
  const cacheName = expectedCacheNameMatch[1];

  const evaluate = new Function(
    'self',
    'caches',
    'fetch',
    'Request',
    'Response',
    `${swSource}`,
  );
  evaluate(selfDouble, caches, fetchMock, FakeRequest, Response);

  async function dispatchLifecycle(type: 'install' | 'activate') {
    const waitPromises: Array<Promise<unknown>> = [];
    const event = {
      waitUntil: vi.fn((p: Promise<unknown>) => {
        waitPromises.push(Promise.resolve(p));
      }),
    };
    for (const handler of listeners.get(type) ?? []) {
      handler(event);
    }
    await Promise.all(waitPromises);
    return { waitUntilSpy: event.waitUntil };
  }

  async function dispatchFetch(reqInit: { url: string; method?: string; mode?: string }) {
    const request = new FakeRequest(reqInit.url, {
      method: reqInit.method ?? 'GET',
      mode: reqInit.mode ?? 'cors',
    });
    const waitPromises: Array<Promise<unknown>> = [];
    let responsePromise: Promise<Response> | null = null;
    const respondWith = vi.fn((p: Promise<Response> | Response) => {
      responsePromise = Promise.resolve(p);
    });
    const waitUntil = vi.fn((p: Promise<unknown>) => {
      waitPromises.push(Promise.resolve(p));
    });

    for (const handler of listeners.get('fetch') ?? []) {
      handler({ request, respondWith, waitUntil });
    }

    const response = responsePromise ? await responsePromise : null;
    await Promise.all(waitPromises);
    return {
      respondedWith: respondWith.mock.calls.length > 0,
      response,
      respondWith,
      waitUntil,
    };
  }

  return {
    cacheName,
    store,
    caches,
    putCalls,
    deleteCalls,
    openCalls,
    fetchMock,
    skipWaiting,
    clientsClaim,
    dispatchLifecycle,
    dispatchFetch,
  };
}

describe('service worker (apps/web-pwa/public/sw.js)', () => {
  it('(1) GET requests starting with /v1/ bypass respondWith and are never saved in Cache Storage', async () => {
    const sw = createSwHarness();

    for (const apiPath of ['/v1/sync/channel-1?after_seq=0', '/v1/share/abc123', '/v1/qr/session']) {
      const res = await sw.dispatchFetch({
        url: `${ORIGIN}${apiPath}`,
        method: 'GET',
        mode: 'cors',
      });
      expect(res.respondedWith).toBe(false);
    }

    expect(sw.fetchMock).not.toHaveBeenCalled();
    expect(sw.openCalls).toHaveLength(0);
    expect(sw.putCalls).toHaveLength(0);
    expect(sw.store.size).toBe(0);
  });

  it('(2) navigation requests are cached and served under key "/", never under their own URL', async () => {
    let online = true;
    const sw = createSwHarness({
      fetchImpl: async (input) => {
        if (!online) throw new TypeError('Network offline');
        const url = typeof input === 'string' ? input : input.url;
        return new Response(`<html>page:${url}</html>`, { status: 200 });
      },
    });

    const nav = await sw.dispatchFetch({
      url: `${ORIGIN}/recetas/tortilla`,
      method: 'GET',
      mode: 'navigate',
    });

    expect(nav.respondedWith).toBe(true);
    expect(nav.response?.status).toBe(200);
    expect(sw.putCalls).toEqual([{ cacheName: sw.cacheName, key: '/' }]);

    const bucket = sw.store.get(sw.cacheName);
    expect(bucket?.has('/')).toBe(true);
    expect(bucket?.has(`${ORIGIN}/recetas/tortilla`)).toBe(false);
    expect(bucket?.has('/recetas/tortilla')).toBe(false);

    // Offline navigation fallback resolves using the '/' cache entry.
    online = false;
    const offlineNav = await sw.dispatchFetch({
      url: `${ORIGIN}/ajustes`,
      method: 'GET',
      mode: 'navigate',
    });
    expect(offlineNav.respondedWith).toBe(true);
    expect(offlineNav.response?.status).toBe(200);
    expect(await offlineNav.response?.text()).toBe(`<html>page:${ORIGIN}/recetas/tortilla</html>`);
    expect(sw.caches.match).toHaveBeenCalledWith('/');
  });

  it('(3) navigation requests to /s/* routes are not stored in Cache Storage', async () => {
    const sw = createSwHarness({
      fetchImpl: async () => new Response('<html>shared-recipe</html>', { status: 200 }),
    });

    const sharedNav = await sw.dispatchFetch({
      url: `${ORIGIN}/s/share-token-01`,
      method: 'GET',
      mode: 'navigate',
    });

    expect(sharedNav.respondedWith).toBe(true);
    expect(sharedNav.response?.status).toBe(200);
    expect(await sharedNav.response?.text()).toBe('<html>shared-recipe</html>');
    expect(sw.openCalls).toHaveLength(0);
    expect(sw.putCalls).toHaveLength(0);
    expect(sw.store.size).toBe(0);
  });

  it('(4) activate deletes all caches whose name is not CACHE_NAME and preserves CACHE_NAME', async () => {
    const sw = createSwHarness({
      initialCaches: {
        'cocinametu-offline-v1': { '/': new Response('old-v1') },
        'cocinametu-offline-0123456789abcdef': { '/': new Response('old-build') },
        'stale-misc-cache': { '/foo': new Response('foo') },
      },
    });

    await sw.dispatchLifecycle('install');
    expect(sw.skipWaiting).toHaveBeenCalledTimes(1);
    expect(sw.store.has(sw.cacheName)).toBe(true);

    await sw.dispatchLifecycle('activate');
    expect(sw.clientsClaim).toHaveBeenCalledTimes(1);
    expect(sw.deleteCalls.sort()).toEqual([
      'cocinametu-offline-0123456789abcdef',
      'cocinametu-offline-v1',
      'stale-misc-cache',
    ]);
    expect(await sw.caches.keys()).toEqual([sw.cacheName]);
  });

  it('(5) only files under /assets/ are cached under their own URL', async () => {
    const sw = createSwHarness({
      fetchImpl: async (input) => {
        const url = typeof input === 'string' ? input : input.url;
        return new Response(`body:${url}`, { status: 200 });
      },
    });

    // Non-/assets/ non-navigation fetches are ignored and not cached.
    for (const nonAsset of ['/manifest.webmanifest', '/icon-192.png', '/otra-cosa.json']) {
      const ignored = await sw.dispatchFetch({
        url: `${ORIGIN}${nonAsset}`,
        method: 'GET',
        mode: 'cors',
      });
      expect(ignored.respondedWith).toBe(false);
    }
    expect(sw.putCalls).toHaveLength(0);

    // Navigation is cached under '/', not its own URL.
    await sw.dispatchFetch({
      url: `${ORIGIN}/mi-recetario`,
      method: 'GET',
      mode: 'navigate',
    });
    expect(sw.putCalls).toEqual([{ cacheName: sw.cacheName, key: '/' }]);

    // /assets/* fetch is cached under its own full URL and served from cache on subsequent request.
    const assetUrl = `${ORIGIN}/assets/app-deadbeef.js`;
    const firstAsset = await sw.dispatchFetch({
      url: assetUrl,
      method: 'GET',
      mode: 'cors',
    });
    expect(firstAsset.respondedWith).toBe(true);
    expect(await firstAsset.response?.text()).toBe(`body:${assetUrl}`);
    expect(sw.putCalls).toContainEqual({ cacheName: sw.cacheName, key: assetUrl });

    const fetchCountAfterMiss = sw.fetchMock.mock.calls.length;
    const secondAsset = await sw.dispatchFetch({
      url: assetUrl,
      method: 'GET',
      mode: 'cors',
    });
    expect(secondAsset.respondedWith).toBe(true);
    expect(await secondAsset.response?.text()).toBe(`body:${assetUrl}`);
    expect(sw.fetchMock).toHaveBeenCalledTimes(fetchCountAfterMiss);

    const bucketKeys = [...(sw.store.get(sw.cacheName)?.keys() ?? [])];
    expect(bucketKeys.sort()).toEqual(['/', assetUrl]);
  });
});
