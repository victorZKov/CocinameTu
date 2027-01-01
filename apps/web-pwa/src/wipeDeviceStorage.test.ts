import { afterEach, describe, expect, it, vi } from 'vitest';
import { wipeDeviceStorage } from './deviceVault.js';
import { WasmPwaBackend } from './wasmBackend.js';

function createEnumerableStorageDouble(initial: Record<string, string> = {}) {
  const map = new Map<string, string>(Object.entries(initial));
  const methods = {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => {
      map.set(key, String(value));
    },
    removeItem: (key: string) => {
      map.delete(key);
    },
    clear: () => {
      map.clear();
    },
    key: (index: number) => [...map.keys()][index] ?? null,
    get length() {
      return map.size;
    },
  };

  const proxy = new Proxy(methods, {
    ownKeys: () => [...map.keys()],
    getOwnPropertyDescriptor: (_target, prop) => {
      if (typeof prop === 'string' && map.has(prop)) {
        return {
          enumerable: true,
          configurable: true,
          value: map.get(prop),
        };
      }
      return undefined;
    },
    has: (_target, prop) => typeof prop === 'string' && (map.has(prop) || prop in methods),
    get: (target, prop) => {
      if (prop in target) {
        return Reflect.get(target, prop);
      }
      if (typeof prop === 'string') {
        return map.get(prop);
      }
      return undefined;
    },
  });

  return {
    storage: proxy as unknown as Storage,
    entries: map,
  };
}

function createWipeEnvDoubles(options: { fetchRejects?: boolean } = {}) {
  const local = createEnumerableStorageDouble({
    cocinametu_device_wrap_token_v1: 'a'.repeat(64),
    cocinametu_persistence_mode_v1: 'remember_encrypted',
    cocinametu_inicio_v1: 'si',
    cocinametu_vault_active_store_v1: 'opfs',
    cocinametu_pwa_recipes_v1: '[{"id":"old"}]',
    cocinametu_extra_flag: '1',
    unrelated_site_key: 'keep-me',
  });
  const session = createEnumerableStorageDouble({
    temp_token: 'secret-session',
    draft: 'tortilla',
  });

  const deletedDatabases: string[] = [];
  const indexedDBDouble = {
    deleteDatabase: vi.fn((name: string) => {
      deletedDatabases.push(name);
      const req: Record<string, unknown> = {};
      queueMicrotask(() => {
        (req.onsuccess as (() => void) | undefined)?.();
      });
      return req as unknown as IDBOpenDBRequest;
    }),
  } as unknown as IDBFactory;

  const opfsFiles = new Map<string, Uint8Array>([
    ['cocinametu_vault_v1.enc', new Uint8Array([1, 2, 3, 4])],
  ]);
  const removedOpfsEntries: string[] = [];
  const navigatorDouble = {
    storage: {
      getDirectory: vi.fn(async () => ({
        removeEntry: vi.fn(async (name: string) => {
          removedOpfsEntries.push(name);
          opfsFiles.delete(name);
        }),
      })),
    },
  };

  const cacheBuckets = new Set<string>([
    'cocinametu-offline-v1',
    'cocinametu-offline-abc123',
  ]);
  const deletedCaches: string[] = [];
  const cachesDouble = {
    keys: vi.fn(async () => [...cacheBuckets]),
    delete: vi.fn(async (name: string) => {
      deletedCaches.push(name);
      return cacheBuckets.delete(name);
    }),
  };

  const fetchMock = vi.fn(async () => {
    if (options.fetchRejects) {
      throw new TypeError('Failed to fetch (offline)');
    }
    return new Response(null, { status: 204 });
  });

  vi.stubGlobal('localStorage', local.storage);
  vi.stubGlobal('sessionStorage', session.storage);
  vi.stubGlobal('indexedDB', indexedDBDouble);
  vi.stubGlobal('navigator', navigatorDouble);
  vi.stubGlobal('caches', cachesDouble);
  vi.stubGlobal('fetch', fetchMock);

  return {
    local,
    session,
    deletedDatabases,
    opfsFiles,
    removedOpfsEntries,
    cacheBuckets,
    deletedCaches,
    fetchMock,
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('wipeDeviceStorage and logoutAndWipeLocalData', () => {
  it('(6) clears all cocinametu* localStorage keys, sessionStorage, IndexedDB vault, OPFS file, and all caches even when fetch rejects', async () => {
    const env = createWipeEnvDoubles({ fetchRejects: true });

    await expect(wipeDeviceStorage()).resolves.toBeUndefined();

    const remainingCocinametuKeys = [...env.local.entries.keys()].filter((k) =>
      k.startsWith('cocinametu'),
    );
    expect(remainingCocinametuKeys).toEqual([]);
    expect(env.local.entries.get('unrelated_site_key')).toBe('keep-me');
    expect(env.session.entries.size).toBe(0);
    expect(env.deletedDatabases).toEqual(['cocinametu_encrypted_vault_db']);
    expect(env.removedOpfsEntries).toEqual(['cocinametu_vault_v1.enc']);
    expect(env.opfsFiles.size).toBe(0);
    expect(env.deletedCaches.sort()).toEqual([
      'cocinametu-offline-abc123',
      'cocinametu-offline-v1',
    ]);
    expect(env.cacheBuckets.size).toBe(0);
    expect(env.fetchMock).toHaveBeenCalledTimes(1);
    expect(env.fetchMock).toHaveBeenCalledWith('/v1/web/logout', { method: 'POST' });
  });

  it('(6+7) logoutAndWipeLocalData wipes all local stores, clears in-memory session, and makes a single POST /v1/web/logout request', async () => {
    const env = createWipeEnvDoubles({ fetchRejects: false });
    const destroyWebSession = vi.fn();

    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      destroyWebSession,
    });

    await backend.logoutAndWipeLocalData();

    expect(destroyWebSession).toHaveBeenCalledTimes(1);
    expect(backend.getLinkedSessionInfo()).toEqual({
      channelId: null,
      deviceLabel: null,
      lastSeq: 0,
    });
    expect(backend.getVaultState().recipeCount).toBe(0);

    const remainingCocinametuKeys = [...env.local.entries.keys()].filter((k) =>
      k.startsWith('cocinametu'),
    );
    expect(remainingCocinametuKeys).toEqual([]);
    expect(env.session.entries.size).toBe(0);
    expect(env.deletedDatabases).toEqual(['cocinametu_encrypted_vault_db']);
    expect(env.removedOpfsEntries).toEqual(['cocinametu_vault_v1.enc']);
    expect(env.opfsFiles.size).toBe(0);
    expect(env.cacheBuckets.size).toBe(0);

    expect(env.fetchMock).toHaveBeenCalledTimes(1);
    expect(env.fetchMock).toHaveBeenCalledWith('/v1/web/logout', { method: 'POST' });
  });

  it('(6+7) logoutAndWipeLocalData completes local wipe and single POST /v1/web/logout attempt even when offline', async () => {
    const env = createWipeEnvDoubles({ fetchRejects: true });
    const destroyWebSession = vi.fn();

    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      destroyWebSession,
    });

    await expect(backend.logoutAndWipeLocalData()).resolves.toBeUndefined();

    expect(destroyWebSession).toHaveBeenCalledTimes(1);
    expect([...env.local.entries.keys()].filter((k) => k.startsWith('cocinametu'))).toEqual([]);
    expect(env.session.entries.size).toBe(0);
    expect(env.deletedDatabases).toEqual(['cocinametu_encrypted_vault_db']);
    expect(env.opfsFiles.size).toBe(0);
    expect(env.cacheBuckets.size).toBe(0);
    expect(env.fetchMock).toHaveBeenCalledTimes(1);
    expect(env.fetchMock).toHaveBeenCalledWith('/v1/web/logout', { method: 'POST' });
  });
});
