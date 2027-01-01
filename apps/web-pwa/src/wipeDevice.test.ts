import { describe, expect, it, vi } from 'vitest';
import { type DeviceVaultEnv, wipeSavedRecipes } from './deviceVault.js';
import { WasmPwaBackend } from './wasmBackend.js';

const ACTIVE = 'cocinametu_vault_active_store_v1';
const TOKEN = 'cocinametu_device_wrap_token_v1';

function storage(entries: Record<string, string>) {
  const data = new Map(Object.entries(entries));
  return {
    data,
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
    removeItem: (key: string) => void data.delete(key),
  };
}

function directory(removeEntry: () => Promise<void>): DeviceVaultEnv['getStorageDirectory'] {
  return async () => ({ removeEntry }) as unknown as FileSystemDirectoryHandle;
}

function database(outcome: 'onsuccess' | 'onerror' | 'onblocked'): IDBFactory {
  return {
    deleteDatabase: () => {
      const request: Record<string, (() => void) | undefined> = {};
      queueMicrotask(() => request[outcome]?.());
      return request;
    },
  } as unknown as IDBFactory;
}

const missing = () => Promise.reject(new DOMException('missing', 'NotFoundError'));
const locked = () => Promise.reject(new DOMException('locked', 'NoModificationAllowedError'));

describe('wiping the recipes of this browser', () => {
  it('succeeds when everything is removed or was never there', async () => {
    const localStorage = storage({ [ACTIVE]: 'indexeddb', [TOKEN]: 'x' });
    await wipeSavedRecipes({
      getStorageDirectory: directory(missing),
      indexedDB: database('onsuccess'),
      localStorage,
    });
    expect(localStorage.data.size).toBe(0);
  });

  it('reports a locked OPFS file, still tries the other stores and remembers where the copy is', async () => {
    const localStorage = storage({ [ACTIVE]: 'opfs', [TOKEN]: 'x' });
    const indexedDB = database('onsuccess');
    const deleteDatabase = vi.spyOn(indexedDB, 'deleteDatabase');
    await expect(
      wipeSavedRecipes({ getStorageDirectory: directory(locked), indexedDB, localStorage }),
    ).rejects.toThrow(/No se ha podido borrar todo/);
    expect(deleteDatabase).toHaveBeenCalledTimes(1);
    expect([...localStorage.data.keys()]).toEqual([ACTIVE]);
  });

  it.each(['onerror', 'onblocked'] as const)('reports an IndexedDB %s', async (outcome) => {
    await expect(
      wipeSavedRecipes({
        getStorageDirectory: directory(missing),
        indexedDB: database(outcome),
        localStorage: storage({}),
      }),
    ).rejects.toThrow(/No se ha podido borrar todo/);
  });

  it('only counts an unavailable OPFS as a failure when the recipes were kept there', async () => {
    const unavailable = () => Promise.reject(new DOMException('no', 'SecurityError'));
    const wipe = (active: string) =>
      wipeSavedRecipes({
        getStorageDirectory: unavailable,
        indexedDB: database('onsuccess'),
        localStorage: storage({ [ACTIVE]: active }),
      });
    await expect(wipe('indexeddb')).resolves.toBeUndefined();
    await expect(wipe('opfs')).rejects.toThrow(/No se ha podido borrar todo/);
  });

  it('keeps the recipes saved when switching to «Borrarlas de aquí» fails', async () => {
    const savePersistenceMode = vi.fn();
    const writeEncryptedVaultBytes = vi.fn(async () => undefined);
    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      readSavedPersistenceMode: () => 'remember_encrypted',
      savePersistenceMode,
      getOrCreateDeviceWrapToken: () => '0'.repeat(64),
      readEncryptedVaultBytes: async () => null,
      writeEncryptedVaultBytes,
      sealDeviceVault: () => new Uint8Array([1]),
      wipeSavedRecipes: async () => {
        throw new Error('No se ha podido borrar todo de este navegador.');
      },
    });
    await expect(backend.setPersistenceMode('ephemeral_ram')).rejects.toThrow(/borrar todo/);
    expect(backend.getPersistenceMode()).toBe('remember_encrypted');
    expect(writeEncryptedVaultBytes).toHaveBeenCalledTimes(1);
    expect(savePersistenceMode).not.toHaveBeenCalled();
  });
});
