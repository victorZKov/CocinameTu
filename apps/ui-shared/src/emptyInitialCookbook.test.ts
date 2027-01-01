import { svelte } from '@sveltejs/vite-plugin-svelte';
import type { Component } from 'svelte';
import { render } from 'svelte/server';
import { createServer } from 'vite';
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest';
import type { RecetarioBackend, SetupState } from './types.js';

type AnySvelteComponent = Component<Record<string, unknown>>;

const originalWindow = (globalThis as Record<string, unknown>).window;
const originalLocalStorage = (globalThis as Record<string, unknown>).localStorage;

function installEmptyBrowserStorage(mode?: 'ephemeral_ram' | 'remember_encrypted'): void {
  const store = new Map<string, string>();
  if (mode) {
    store.set('cocinametu_persistence_mode_v1', mode);
  }
  const storage = {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => {
      store.set(key, value);
    },
    removeItem: (key: string) => {
      store.delete(key);
    },
    clear: () => {
      store.clear();
    },
    key: (idx: number) => Array.from(store.keys())[idx] ?? null,
    get length() {
      return store.size;
    },
  };
  (globalThis as Record<string, unknown>).localStorage = storage;
  (globalThis as Record<string, unknown>).window = {
    location: { origin: 'https://cocinametu.es', pathname: '/app', hash: '' },
    addEventListener: () => {},
    removeEventListener: () => {},
  };
}

function restoreGlobals(): void {
  const g = globalThis as Record<string, unknown>;
  if (originalWindow === undefined) delete g.window;
  else g.window = originalWindow;
  if (originalLocalStorage === undefined) delete g.localStorage;
  else g.localStorage = originalLocalStorage;
}

describe('UI-30: fresh WasmPwaBackend starts with empty user cookbook', () => {
  let serverPromise: ReturnType<typeof createServer> | null = null;
  let cacheDir: string | null = null;

  async function getServer() {
    if (!serverPromise) {
      const osSpec = 'node:os';
      const pathSpec = 'node:path';
      const os = (await import(/* @vite-ignore */ osSpec)) as { tmpdir: () => string };
      const path = (await import(/* @vite-ignore */ pathSpec)) as {
        join: (...parts: string[]) => string;
      };
      cacheDir = path.join(os.tmpdir(), `cocinametu-vitest-${crypto.randomUUID()}`);
      serverPromise = createServer({
        configFile: false,
        cacheDir,
        plugins: [
          {
            name: 'stub-wasm-pkg-empty-cookbook',
            enforce: 'pre',
            resolveId(id) {
              if (id.endsWith('/wasm-pkg/wasm_web.js') || id === './wasm-pkg/wasm_web.js') {
                return '\0virtual:wasm-web-empty-stub';
              }
              return null;
            },
            load(id) {
              if (id === '\0virtual:wasm-web-empty-stub') {
                return `
                  export default async function init() {}
                  export const wasm_destroy_web_session = () => {};
                  export const wasm_compute_book_metrics = (count) =>
                    JSON.stringify({ estimated_pages: count === 0 ? 16 : 24, spine_width_mm: 2.0, gutter_mm: 12.0 });
                  export const wasm_parse_ocr_recipe = () => {
                    throw new Error('Starter OCR seeding must not be invoked on fresh open');
                  };
                  export const wasm_open_device_vault = () => {
                    throw new Error('No vault expected');
                  };
                  export const wasm_seal_device_vault = () => new Uint8Array(0);
                  export const wasm_export_cocina_file = () => {
                    throw new Error('Empty export should be rejected before wasm');
                  };
                `;
              }
              return null;
            },
          },
          svelte({ compilerOptions: { dev: false } }),
        ],
        server: { middlewareMode: true },
        appType: 'custom',
        optimizeDeps: { noDiscovery: true },
        logLevel: 'silent',
      });
    }
    return serverPromise;
  }

  afterEach(() => {
    restoreGlobals();
  });

  afterAll(async () => {
    if (serverPromise) {
      const server = await serverPromise;
      await server.close();
    }
    if (cacheDir) {
      const fsSpec = 'node:fs';
      const fs = (await import(/* @vite-ignore */ fsSpec)) as {
        rmSync: (p: string, opts: { recursive: boolean; force: boolean }) => void;
      };
      fs.rmSync(cacheDir, { recursive: true, force: true });
    }
  });

  it('starts with 0 recipes, 0 book recipes, and empty export without starter demo recipes', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('../../web-pwa/src/wasmBackend.ts', import.meta.url).pathname,
    )) as { WasmPwaBackend: new () => RecetarioBackend };

    for (const mode of ['remember_encrypted', 'ephemeral_ram'] as const) {
      installEmptyBrowserStorage(mode);
      const backend = new mod.WasmPwaBackend();

      const recipes = await backend.listRecipes();
      expect(recipes).toEqual([]);

      const status = await backend.getBackupStatus();
      expect(status.active_recipes_count).toBe(0);

      const bookPreview = await backend.previewBookStudio({
        title: 'Mi libro familiar',
        subtitle: '',
        dedication: '',
        binding_type: 'hardcover',
        trim_size: 'editorial_170x240',
        paper_ppi: 400,
        template_style: 'classic_family',
      });
      expect(bookPreview.chapters.flatMap((ch) => ch.recipe_ids)).toEqual([]);

      await expect(
        backend.exportCocinaFile(
          {
            recipe_ids: recipes.map((r) => r.doc.id),
            bundle_title: 'Copia de mis recetas',
            shared_by: null,
            covers: {},
          },
          null,
        ),
      ).rejects.toThrow(/al menos una receta/i);
    }
  });

  it('SettingsView copy panel disables export when cookbook has 0 recipes', async () => {
    installEmptyBrowserStorage('remember_encrypted');
    const server = await getServer();
    const settingsMod = (await server.ssrLoadModule(
      new URL('./views/SettingsView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const backendStub = {
      runtimeKind: 'wasm-pwa',
      canImportLinks: false,
      canMakeBook: false,
      exportCocinaFile: vi.fn(),
    } as unknown as RecetarioBackend;
    const setup: SetupState = { done: true, lock: false, locked: false, way: null };

    const { body } = render(settingsMod.default, {
      props: {
        backend: backendStub,
        recipes: [],
        panel: 'copy',
        setup,
        onLockChanged: () => {},
        onGo: () => {},
        onBack: () => {},
        onNotify: () => {},
      },
    });

    expect(body).toContain('tus 0 recetas');
    expect(body).toMatch(/<button[^>]*disabled=""[^>]*>[\s\S]*?Guardar la copia/);
  });

  it('wasmBackend source no longer defines STARTER_OCR_TEXTS or ensureSeeded', async () => {
    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readFileSync: (path: string, enc: 'utf8') => string;
    };
    const src = fs.readFileSync(
      new URL('../../web-pwa/src/wasmBackend.ts', import.meta.url).pathname,
      'utf8',
    );
    expect(src).not.toContain('STARTER_OCR_TEXTS');
    expect(src).not.toContain('ensureSeeded');
  });
});
