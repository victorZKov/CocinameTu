import { describe, expect, it, vi } from 'vitest';
import type { RecipeCardItem } from '@recetario/ui-shared';
import {
  readEncryptedVaultBytes,
  writeEncryptedVaultBytes,
  type DeviceVaultEnv,
} from './deviceVault.js';
import { WasmPwaBackend } from './wasmBackend.js';

function createMockMemoryStorage(): Pick<Storage, 'getItem' | 'setItem' | 'removeItem'> {
  const map = new Map<string, string>();
  return {
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => {
      map.set(key, value);
    },
    removeItem: (key) => {
      map.delete(key);
    },
  };
}

function createMockIdb(options: { failWrite?: boolean } = {}): IDBFactory {
  const store = new Map<string, Uint8Array>();
  return {
    open: () => {
      const req: Record<string, unknown> = {};
      const db = {
        objectStoreNames: { contains: () => true },
        createObjectStore: () => undefined,
        close: () => undefined,
        transaction: (_name: string, _mode: string) => {
          const tx: Record<string, unknown> = {};
          const finish = (cbName: 'oncomplete' | 'onerror') => {
            queueMicrotask(() => {
              const fn = tx[cbName] as (() => void) | undefined;
              fn?.();
            });
          };
          return {
            objectStore: () => ({
              put: (val: Uint8Array, key: string) => {
                if (options.failWrite) {
                  tx.error = new Error('QuotaExceededError');
                  finish('onerror');
                } else {
                  store.set(key, new Uint8Array(val));
                  finish('oncomplete');
                }
              },
              get: (key: string) => {
                const getReq: Record<string, unknown> = {};
                queueMicrotask(() => {
                  const found = store.get(key);
                  getReq.result = found ? new Uint8Array(found) : undefined;
                  (getReq.onsuccess as (() => void) | undefined)?.();
                });
                return getReq;
              },
              delete: (key: string) => {
                store.delete(key);
                finish('oncomplete');
              },
            }),
            set oncomplete(fn: (() => void) | undefined) {
              tx.oncomplete = fn;
            },
            set onerror(fn: (() => void) | undefined) {
              tx.onerror = fn;
            },
            set onabort(fn: (() => void) | undefined) {
              tx.onabort = fn;
            },
            get error() {
              return tx.error;
            },
          };
        },
      };
      queueMicrotask(() => {
        req.result = db;
        (req.onsuccess as (() => void) | undefined)?.();
      });
      return req as unknown as IDBOpenDBRequest;
    },
  } as unknown as IDBFactory;
}

function createMockOpfs(options: {
  failWrite?: boolean;
  failRemove?: boolean;
} = {}): {
  envDir: () => Promise<FileSystemDirectoryHandle>;
  files: Map<string, Uint8Array>;
  state: { failWrite: boolean; failRemove: boolean };
} {
  const files = new Map<string, Uint8Array>();
  const state = {
    failWrite: Boolean(options.failWrite),
    failRemove: Boolean(options.failRemove),
  };

  const dirHandle = {
    getFileHandle: async (name: string, opts?: { create?: boolean }) => {
      if (!opts?.create && !files.has(name)) {
        throw new Error('NotFoundError');
      }
      return {
        createWritable: async () => {
          if (state.failWrite) {
            throw new Error('OPFS createWritable blocked');
          }
          let pending = new Uint8Array(0);
          return {
            write: async (buf: ArrayBuffer) => {
              pending = new Uint8Array(buf);
            },
            close: async () => {
              files.set(name, pending);
            },
          };
        },
        getFile: async () => ({
          arrayBuffer: async () => {
            const existing = files.get(name);
            if (!existing) throw new Error('NotFoundError');
            const copy = new Uint8Array(existing.byteLength);
            copy.set(existing);
            return copy.buffer;
          },
        }),
      };
    },
    removeEntry: async (name: string) => {
      if (state.failRemove) {
        throw new Error('OPFS removeEntry blocked');
      }
      files.delete(name);
    },
  } as unknown as FileSystemDirectoryHandle;

  return {
    envDir: async () => dirHandle,
    files,
    state,
  };
}

function sampleCard(id: string, title: string): RecipeCardItem {
  return {
    doc: {
      schema_version: 1,
      id,
      title,
      author_note: null,
      servings_base: 4,
      prep_minutes: 10,
      cook_minutes: 15,
      difficulty: 'easy',
      category: 'main',
      flavors: { sweet: 1, salty: 2, sour: 0, bitter: 0, umami: 2, spicy: 0 },
      ingredients: [],
      steps: [],
    },
    slug: 'receta',
    total_minutes: 25,
    dietary_flags: [],
    times_cooked: 0,
    family_rating: null,
    cover_data_url: null,
    variant_of_recipe_id: null,
  };
}

describe('OPFS / IndexedDB consistency on partial write failure', () => {
  it('deletes stale OPFS copy and prefers IndexedDB after OPFS fallback', async () => {
    const opfs = createMockOpfs();
    const env: DeviceVaultEnv = {
      getStorageDirectory: opfs.envDir,
      indexedDB: createMockIdb(),
      localStorage: createMockMemoryStorage(),
    };

    const v1 = new Uint8Array([1, 1, 1]);
    await writeEncryptedVaultBytes(v1, env);
    expect(await readEncryptedVaultBytes(env)).toEqual(v1);

    // OPFS starts failing -> falls back to IndexedDB and removes stale OPFS entry.
    opfs.state.failWrite = true;
    const v2 = new Uint8Array([2, 2, 2, 2]);
    await writeEncryptedVaultBytes(v2, env);
    expect(opfs.files.size).toBe(0);
    expect(await readEncryptedVaultBytes(env)).toEqual(v2);

    // OPFS works again -> v3 is written to OPFS and read back.
    opfs.state.failWrite = false;
    const v3 = new Uint8Array([3, 3, 3]);
    await writeEncryptedVaultBytes(v3, env);
    expect(await readEncryptedVaultBytes(env)).toEqual(v3);
  });

  it('still reads newer IndexedDB bytes even if removing the stale OPFS file fails', async () => {
    const opfs = createMockOpfs({ failRemove: true });
    const env: DeviceVaultEnv = {
      getStorageDirectory: opfs.envDir,
      indexedDB: createMockIdb(),
      localStorage: createMockMemoryStorage(),
    };

    const v1 = new Uint8Array([10, 10]);
    await writeEncryptedVaultBytes(v1, env);

    opfs.state.failWrite = true;
    const v2 = new Uint8Array([20, 20, 20]);
    await writeEncryptedVaultBytes(v2, env);

    // Stale v1 still physically exists in OPFS because removeEntry threw,
    // yet readEncryptedVaultBytes returns v2 from IndexedDB.
    expect(opfs.files.size).toBe(1);
    expect(await readEncryptedVaultBytes(env)).toEqual(v2);
  });

  it('throws when both OPFS and IndexedDB writes fail', async () => {
    const opfs = createMockOpfs({ failWrite: true });
    const env: DeviceVaultEnv = {
      getStorageDirectory: opfs.envDir,
      indexedDB: createMockIdb({ failWrite: true }),
      localStorage: createMockMemoryStorage(),
    };

    await expect(writeEncryptedVaultBytes(new Uint8Array([1, 2, 3]), env)).rejects.toThrow();
  });
});

describe('WasmPwaBackend vault write error propagation', () => {
  it('propagates a clear Spanish error and sets lastPersistError when persistence fails', async () => {
    let shouldFailWrite = true;
    const savePersistenceMode = vi.fn();

    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      readSavedPersistenceMode: () => 'remember_encrypted',
      savePersistenceMode,
      getOrCreateDeviceWrapToken: () => '0'.repeat(64),
      readEncryptedVaultBytes: async () => null,
      writeEncryptedVaultBytes: async () => {
        if (shouldFailWrite) {
          throw new Error('QuotaExceededError');
        }
      },
      sealDeviceVault: () => new Uint8Array([7, 8, 9]),
      parseOcrRecipe: () => '{"id":"r1"}',
      buildRecipeCardJson: () => JSON.stringify(sampleCard('r1', 'Lentejas')),
    });

    await expect(
      backend.saveRecipe(sampleCard('r1', 'Lentejas').doc, 'manual'),
    ).rejects.toThrow(
      /No se han podido guardar tus recetas en el almacenamiento de este navegador/,
    );
    expect(backend.getVaultState().lastPersistError).toContain(
      'No se han podido guardar tus recetas',
    );
    // Recipe remains in memory so user can export a backup.
    expect(backend.getVaultState().recipeCount).toBe(1);

    // Once storage succeeds again, lastPersistError is cleared.
    shouldFailWrite = false;
    await backend.saveRecipe(sampleCard('r2', 'Lentejas 2').doc, 'manual');
    expect(backend.getVaultState().lastPersistError).toBeNull();
  });

  it('rolls back mode change to remember_encrypted if initial vault write fails', async () => {
    const savePersistenceMode = vi.fn();
    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      readSavedPersistenceMode: () => 'ephemeral_ram',
      savePersistenceMode,
      getOrCreateDeviceWrapToken: () => '0'.repeat(64),
      readEncryptedVaultBytes: async () => null,
      writeEncryptedVaultBytes: async () => {
        throw new Error('Disk full');
      },
      sealDeviceVault: () => new Uint8Array([1, 2, 3]),
    });

    const shown: string[] = [];
    backend.subscribeState((state) => {
      shown.push(`${state.persistenceMode} ${state.lastPersistError}`);
    });

    await expect(backend.setPersistenceMode('remember_encrypted')).rejects.toThrow(
      /No se han podido guardar tus recetas/,
    );
    // Ni se enseña el modo que no ha llegado a activarse ni el error sale además por el estado.
    expect([...new Set(shown)]).toEqual(['ephemeral_ram null']);
    expect(backend.getPersistenceMode()).toBe('ephemeral_ram');
    expect(savePersistenceMode).not.toHaveBeenCalled();
  });
});
