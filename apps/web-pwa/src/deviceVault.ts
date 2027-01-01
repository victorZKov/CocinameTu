export type WebPersistenceMode = 'ephemeral_ram' | 'remember_encrypted';
export type VaultStoreBackend = 'opfs' | 'indexeddb';

const OPFS_VAULT_FILENAME = 'cocinametu_vault_v1.enc';
const IDB_NAME = 'cocinametu_encrypted_vault_db';
const IDB_STORE = 'vault_blobs';
const IDB_BLOB_KEY = 'encrypted_vault_bytes';
const TOKEN_STORAGE_KEY = 'cocinametu_device_wrap_token_v1';
const MODE_STORAGE_KEY = 'cocinametu_persistence_mode_v1';
const SETUP_STORAGE_KEY = 'cocinametu_inicio_v1';
const ACTIVE_STORE_KEY = 'cocinametu_vault_active_store_v1';

export interface DeviceVaultEnv {
  getStorageDirectory?: () => Promise<FileSystemDirectoryHandle>;
  indexedDB?: IDBFactory;
  localStorage?: Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;
}

function defaultEnv(override?: DeviceVaultEnv): DeviceVaultEnv {
  return {
    getStorageDirectory:
      override?.getStorageDirectory ??
      (typeof navigator !== 'undefined' && navigator.storage?.getDirectory
        ? () => navigator.storage.getDirectory()
        : undefined),
    indexedDB:
      override && 'indexedDB' in override
        ? override.indexedDB
        : typeof indexedDB !== 'undefined'
          ? indexedDB
          : undefined,
    localStorage:
      override && 'localStorage' in override
        ? override.localStorage
        : typeof localStorage !== 'undefined'
          ? localStorage
          : undefined,
  };
}

function randomTokenHex(): string {
  const buf = new Uint8Array(32);
  crypto.getRandomValues(buf);
  return Array.from(buf, (b) => b.toString(16).padStart(2, '0')).join('');
}

/** Las recetas se guardan en este navegador salvo que la persona haya elegido borrarlas al cerrar. */
export function readSavedPersistenceMode(): WebPersistenceMode {
  try {
    return localStorage.getItem(MODE_STORAGE_KEY) === 'ephemeral_ram'
      ? 'ephemeral_ram'
      : 'remember_encrypted';
  } catch {
    return 'ephemeral_ram';
  }
}

export function savePersistenceMode(mode: WebPersistenceMode): void {
  try {
    localStorage.setItem(MODE_STORAGE_KEY, mode);
  } catch {
    // Sin almacenamiento no se puede recordar la elección.
  }
}

export function readSetupDone(): boolean {
  try {
    return localStorage.getItem(SETUP_STORAGE_KEY) === 'si';
  } catch {
    return false;
  }
}

export function saveSetupDone(): void {
  try {
    localStorage.setItem(SETUP_STORAGE_KEY, 'si');
  } catch {
    // Sin almacenamiento, el asistente volverá a salir la próxima vez.
  }
}

export function getOrCreateDeviceWrapToken(): string {
  try {
    const existing = localStorage.getItem(TOKEN_STORAGE_KEY);
    if (existing && existing.length >= 32) {
      return existing;
    }
    const created = randomTokenHex();
    localStorage.setItem(TOKEN_STORAGE_KEY, created);
    return created;
  } catch {
    return randomTokenHex();
  }
}

function readActiveStore(env: DeviceVaultEnv): VaultStoreBackend | null {
  try {
    const raw = env.localStorage?.getItem(ACTIVE_STORE_KEY);
    if (raw === 'opfs' || raw === 'indexeddb') return raw;
    return null;
  } catch {
    return null;
  }
}

function saveActiveStore(env: DeviceVaultEnv, store: VaultStoreBackend): void {
  try {
    env.localStorage?.setItem(ACTIVE_STORE_KEY, store);
  } catch {
    // Si localStorage no está disponible, se mantiene la limpieza cruzada de almacenes.
  }
}

function openIdb(idbFactory: IDBFactory): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = idbFactory.open(IDB_NAME, 1);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(IDB_STORE)) {
        db.createObjectStore(IDB_STORE);
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error('No se pudo abrir IndexedDB'));
  });
}

async function removeOpfsVaultFile(env: DeviceVaultEnv): Promise<void> {
  if (!env.getStorageDirectory) return;
  try {
    const root = await env.getStorageDirectory();
    await root.removeEntry(OPFS_VAULT_FILENAME);
  } catch {
    // Puede no existir o estar restringido; `ACTIVE_STORE_KEY` evita leer copias obsoletas.
  }
}

async function removeIdbVaultBlob(env: DeviceVaultEnv): Promise<void> {
  if (!env.indexedDB) return;
  try {
    const db = await openIdb(env.indexedDB);
    await new Promise<void>((resolve) => {
      const tx = db.transaction(IDB_STORE, 'readwrite');
      tx.objectStore(IDB_STORE).delete(IDB_BLOB_KEY);
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => {
        db.close();
        resolve();
      };
      tx.onabort = () => {
        db.close();
        resolve();
      };
    });
  } catch {
    // Ignorar errores al limpiar copias obsoletas en IndexedDB.
  }
}

async function readFromOpfs(env: DeviceVaultEnv): Promise<Uint8Array | null> {
  if (!env.getStorageDirectory) return null;
  try {
    const root = await env.getStorageDirectory();
    const handle = await root.getFileHandle(OPFS_VAULT_FILENAME, { create: false });
    const file = await handle.getFile();
    const buf = await file.arrayBuffer();
    return buf.byteLength > 0 ? new Uint8Array(buf) : null;
  } catch {
    return null;
  }
}

async function readFromIdb(env: DeviceVaultEnv): Promise<Uint8Array | null> {
  if (!env.indexedDB) return null;
  try {
    const db = await openIdb(env.indexedDB);
    return await new Promise<Uint8Array | null>((resolve) => {
      const tx = db.transaction(IDB_STORE, 'readonly');
      const getReq = tx.objectStore(IDB_STORE).get(IDB_BLOB_KEY);
      getReq.onsuccess = () => {
        db.close();
        const res = getReq.result as Uint8Array | ArrayBuffer | undefined;
        if (res instanceof Uint8Array && res.byteLength > 0) resolve(res);
        else if (res instanceof ArrayBuffer && res.byteLength > 0) resolve(new Uint8Array(res));
        else resolve(null);
      };
      getReq.onerror = () => {
        db.close();
        resolve(null);
      };
    });
  } catch {
    return null;
  }
}

export async function writeEncryptedVaultBytes(
  encryptedBytes: Uint8Array,
  overrideEnv?: DeviceVaultEnv,
): Promise<void> {
  const env = defaultEnv(overrideEnv);
  const copy = new Uint8Array(encryptedBytes.byteLength);
  copy.set(encryptedBytes);

  // 1. Preferir Origin Private File System (OPFS)
  if (env.getStorageDirectory) {
    try {
      const root = await env.getStorageDirectory();
      const handle = await root.getFileHandle(OPFS_VAULT_FILENAME, { create: true });
      const writable = await handle.createWritable();
      await writable.write(copy.buffer);
      await writable.close();
      saveActiveStore(env, 'opfs');
      await removeIdbVaultBlob(env);
      return;
    } catch {
      // Caer a IndexedDB cifrado si OPFS está restringido o falla al escribir.
    }
  }

  // 2. Fallback cifrado en IndexedDB
  if (!env.indexedDB) {
    throw new Error('No se ha podido guardar la bóveda cifrada: almacenamiento no disponible.');
  }
  const db = await openIdb(env.indexedDB);
  await new Promise<void>((resolve, reject) => {
    const tx = db.transaction(IDB_STORE, 'readwrite');
    tx.objectStore(IDB_STORE).put(copy, IDB_BLOB_KEY);
    tx.oncomplete = () => {
      db.close();
      resolve();
    };
    tx.onerror = () => {
      db.close();
      reject(tx.error ?? new Error('Error guardando bóveda cifrada en IndexedDB'));
    };
    tx.onabort = () => {
      db.close();
      reject(tx.error ?? new Error('Operación cancelada al guardar la bóveda en IndexedDB'));
    };
  });
  saveActiveStore(env, 'indexeddb');
  await removeOpfsVaultFile(env);
}

export async function readEncryptedVaultBytes(
  overrideEnv?: DeviceVaultEnv,
): Promise<Uint8Array | null> {
  const env = defaultEnv(overrideEnv);
  const activeStore = readActiveStore(env);

  if (activeStore === 'indexeddb') {
    const idbBytes = await readFromIdb(env);
    if (idbBytes) return idbBytes;
    return readFromOpfs(env);
  }

  const opfsBytes = await readFromOpfs(env);
  if (opfsBytes) return opfsBytes;
  return readFromIdb(env);
}

const WIPE_FAILED =
  'No se ha podido borrar todo de este navegador. Cierra las demás páginas de CocinameTu y vuelve a intentarlo.';

async function deleteOpfsVault(env: DeviceVaultEnv, wasActive: boolean): Promise<boolean> {
  if (!env.getStorageDirectory) return true;
  let root: FileSystemDirectoryHandle;
  try {
    root = await env.getStorageDirectory();
  } catch {
    // Hay navegadores que no dejan usar este almacén: solo es un fallo si las recetas estaban en él.
    return !wasActive;
  }
  try {
    await root.removeEntry(OPFS_VAULT_FILENAME);
    return true;
  } catch (err) {
    return (err as { name?: unknown } | null)?.name === 'NotFoundError';
  }
}

async function deleteIdbVault(env: DeviceVaultEnv, wasActive: boolean): Promise<boolean> {
  const factory = env.indexedDB;
  if (!factory) return true;
  try {
    return await new Promise<boolean>((resolve) => {
      const del = factory.deleteDatabase(IDB_NAME);
      del.onsuccess = () => resolve(true);
      del.onerror = () => resolve(false);
      // Otra página abierta impide borrarlo.
      del.onblocked = () => resolve(false);
    });
  } catch {
    return !wasActive;
  }
}

/**
 * Borra las recetas guardadas en este navegador. Conserva el tamaño de letra y las demás preferencias.
 * Intenta borrar todos los almacenes y, si alguno falla, termina con un error.
 */
export async function wipeSavedRecipes(overrideEnv?: DeviceVaultEnv): Promise<void> {
  const env = defaultEnv(overrideEnv);
  const active = readActiveStore(env);
  const opfsDone = await deleteOpfsVault(env, active === 'opfs');
  const idbDone = await deleteIdbVault(env, active === 'indexeddb');
  let keysDone = true;
  try {
    env.localStorage?.removeItem(TOKEN_STORAGE_KEY);
    env.localStorage?.removeItem('cocinametu_pwa_recipes_v1');
    // Si queda una copia, se conserva el dato de dónde está para poder reintentar el borrado.
    if (opfsDone && idbDone) env.localStorage?.removeItem(ACTIVE_STORE_KEY);
  } catch {
    keysDone = false;
  }
  if (!opfsDone || !idbDone || !keysDone) throw new Error(WIPE_FAILED);
}

/**
 * Borra todo lo que la aplicación ha guardado en este navegador, también sin conexión. Intenta todos los
 * pasos y, si alguno falla, termina con un error.
 */
export async function wipeDeviceStorage(overrideEnv?: DeviceVaultEnv): Promise<void> {
  let complete = true;
  try {
    await wipeSavedRecipes(overrideEnv);
  } catch {
    complete = false;
  }
  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith('cocinametu')) continue;
      if (key === ACTIVE_STORE_KEY && !complete) continue;
      localStorage.removeItem(key);
    }
    sessionStorage.clear();
  } catch {
    complete = false;
  }
  if (typeof caches !== 'undefined') {
    try {
      for (const name of await caches.keys()) await caches.delete(name);
    } catch {
      complete = false;
    }
  }

  try {
    await fetch('/v1/web/logout', { method: 'POST' });
  } catch {
    // En modo 100 % offline el servidor local puede no estar activo
  }
  if (!complete) throw new Error(WIPE_FAILED);
}
