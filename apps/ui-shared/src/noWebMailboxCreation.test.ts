import { svelte } from '@sveltejs/vite-plugin-svelte';
import type { Component } from 'svelte';
import { render } from 'svelte/server';
import { createServer } from 'vite';
import { afterAll, describe, expect, it, vi } from 'vitest';
import type { RecetarioBackend, SetupState } from './types.js';

type AnySvelteComponent = Component<Record<string, unknown>>;

const NO_WINDOW = typeof window === 'undefined';

function makeWebBackendStub(): RecetarioBackend {
  return {
    runtimeKind: 'wasm-pwa',
    canImportLinks: false,
    canMakeBook: false,
    setup: vi.fn(async (): Promise<SetupState> => ({
      done: true,
      lock: false,
      locked: false,
      way: null,
    })),
    finishSetup: vi.fn(async () => {}),
    writtenFields: vi.fn(),
    saveWrittenRecipe: vi.fn(),
    reviewRecipe: vi.fn(),
    applySuggestions: vi.fn(),
    draftFields: vi.fn(),
    rebuildDraft: vi.fn(),
    updateRecipe: vi.fn(),
    deleteRecipe: vi.fn(),
    setFamilyRating: vi.fn(),
    markCooked: vi.fn(),
    listRecipes: vi.fn(async () => []),
    searchHybrid: vi.fn(),
    parseCapture: vi.fn(),
    parseHtml: vi.fn(),
    saveRecipe: vi.fn(),
    scaleRecipe: vi.fn(),
    analyzeNutrition: vi.fn(),
    suggestVariants: vi.fn(),
    saveVariantAsNewRecipe: vi.fn(),
    attachPhotoDataUrl: vi.fn(),
    setCookingWakeLock: vi.fn(async () => false),
    previewBookStudio: vi.fn(),
    compileBookPdfs: vi.fn(),
    quotePrintOrder: vi.fn(),
    getBackupStatus: vi.fn(),
    createShareLink: vi.fn(),
    listShareLinks: vi.fn(async () => []),
    revokeShareLink: vi.fn(),
    exportCocinaFile: vi.fn(),
    encodeOfflineQr: vi.fn(),
    previewImport: vi.fn(),
    applyImport: vi.fn(),
    createCollaborativeMailbox: vi.fn(),
    submitToCollaborativeMailbox: vi.fn(),
  };
}

describe('UI-05: web PWA does not expose unpersisted mailbox creation', () => {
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
            name: 'stub-wasm-pkg-for-test',
            enforce: 'pre',
            resolveId(id) {
              if (id.endsWith('/wasm-pkg/wasm_web.js') || id === './wasm-pkg/wasm_web.js') {
                return '\0virtual:wasm-web-stub';
              }
              return null;
            },
            load(id) {
              if (id === '\0virtual:wasm-web-stub') {
                return 'export default async function init() {}; export const wasm_destroy_web_session = () => {};';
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

  it('SettingsView in web mode does not render any mailbox creation control', async () => {
    if (NO_WINDOW) {
      (globalThis as Record<string, unknown>).window = {
        location: { origin: 'https://cocinametu.es', pathname: '/app', hash: '' },
        addEventListener: () => {},
        removeEventListener: () => {},
      };
    }
    const server = await getServer();
    const settingsMod = (await server.ssrLoadModule(
      new URL('./views/SettingsView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const backend = makeWebBackendStub();
    const setup: SetupState = { done: true, lock: false, locked: false, way: null };

    for (const panel of [undefined, 'copy', 'computer', 'privacy'] as const) {
      const { body } = render(settingsMod.default, {
        props: {
          backend,
          recipes: [],
          panel,
          setup,
          onLockChanged: () => {},
          onGo: () => {},
          onBack: () => {},
          onNotify: () => {},
        },
      });
      expect(body).not.toMatch(/crear\s+buz[oó]n|buz[oó]n\s+familiar|createFamilyMailbox|createCollaborativeMailbox/i);
    }
  });

  it('WebSettings and PublicLandingView do not offer mailbox creation', async () => {
    const server = await getServer();
    const webSettingsMod = (await server.ssrLoadModule(
      new URL('../../web-pwa/src/components/WebSettings.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };
    const landingMod = (await server.ssrLoadModule(
      new URL('../../web-pwa/src/routes/PublicLandingView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const webBackend = {
      getPersistenceMode: () => 'remember_encrypted',
      setPersistenceMode: vi.fn(async () => {}),
      logoutAndWipeLocalData: vi.fn(async () => {}),
      startQrWebSession: vi.fn(),
    };

    const webSettingsHtml = render(webSettingsMod.default, {
      props: { backend: webBackend, onReload: () => {}, onGoHome: () => {} },
    }).body;
    expect(webSettingsHtml).toContain('Guardar mis recetas');
    expect(webSettingsHtml).not.toMatch(/buz[oó]n|mailbox/i);

    const landingHtml = render(landingMod.default, {
      props: { backend: webBackend, onGo: () => {} },
    }).body;
    expect(landingHtml).toContain('Cuenta tu receta en voz alta y queda escrita');
    expect(landingHtml).not.toMatch(/crear\s+buz[oó]n|buz[oó]n\s+familiar|mailbox/i);
  });

  it('WasmPwaBackend has no createFamilyMailbox method and UI routes never call createCollaborativeMailbox', async () => {
    const server = await getServer();
    const wasmBackendMod = (await server.ssrLoadModule(
      new URL('../../web-pwa/src/wasmBackend.ts', import.meta.url).pathname,
    )) as { WasmPwaBackend: new () => Record<string, unknown> };

    const instance = new wasmBackendMod.WasmPwaBackend();
    expect('createFamilyMailbox' in instance).toBe(false);
    expect(instance.createFamilyMailbox).toBeUndefined();

    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readFileSync: (path: string, enc: 'utf8') => string;
    };
    const uiFiles = [
      '../../web-pwa/src/App.svelte',
      '../../web-pwa/src/components/WebSettings.svelte',
      '../../web-pwa/src/routes/PublicLandingView.svelte',
      './views/SettingsView.svelte',
    ];
    for (const rel of uiFiles) {
      const src = fs.readFileSync(new URL(rel, import.meta.url).pathname, 'utf8');
      expect(src).not.toContain('createCollaborativeMailbox');
      expect(src).not.toContain('createFamilyMailbox');
    }
  });
});
