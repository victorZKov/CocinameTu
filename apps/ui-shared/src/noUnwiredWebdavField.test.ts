import { svelte } from '@sveltejs/vite-plugin-svelte';
import type { Component } from 'svelte';
import { render } from 'svelte/server';
import { createServer } from 'vite';
import { afterAll, describe, expect, it, vi } from 'vitest';
import type { RecetarioBackend, SetupState } from './types.js';

type AnySvelteComponent = Component<Record<string, unknown>>;

function makeBackendStub(): RecetarioBackend {
  return {
    runtimeKind: 'wasm-pwa',
    canImportLinks: false,
    canMakeBook: false,
    setup: vi.fn(),
    finishSetup: vi.fn(),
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
    setCookingWakeLock: vi.fn(),
    previewBookStudio: vi.fn(),
    compileBookPdfs: vi.fn(),
    quotePrintOrder: vi.fn(),
    getBackupStatus: vi.fn(),
    createShareLink: vi.fn(),
    listShareLinks: vi.fn(),
    revokeShareLink: vi.fn(),
    exportCocinaFile: vi.fn(),
    encodeOfflineQr: vi.fn(),
    previewImport: vi.fn(),
    applyImport: vi.fn(),
    createCollaborativeMailbox: vi.fn(),
    submitToCollaborativeMailbox: vi.fn(),
  };
}

describe('UI-33: SettingsView and WebSettings do not render unwired WebDAV or NAS fields', () => {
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
        plugins: [svelte({ compilerOptions: { dev: false } })],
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

  it('SettingsView does not render webdavUrl, NAS configuration, or automatic upload claims', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('./views/SettingsView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const backend = makeBackendStub();
    const setup: SetupState = { done: true, lock: false, locked: false, way: null };

    for (const panel of [undefined, 'copy', 'computer', 'privacy'] as const) {
      const { body } = render(mod.default, {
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
      expect(body).not.toMatch(/webdav|webdavUrl|webdav-endpoint|Configurar NAS|\bNAS\b|copias autom[aá]ticas/i);
    }
  });

  it('WebSettings does not render webdavUrl, NAS configuration, or automatic upload claims', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('../../web-pwa/src/components/WebSettings.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const webBackend = {
      getPersistenceMode: () => 'remember_encrypted',
      setPersistenceMode: vi.fn(async () => {}),
      logoutAndWipeLocalData: vi.fn(async () => {}),
      startQrWebSession: vi.fn(),
    };

    const { body } = render(mod.default, {
      props: {
        backend: webBackend,
        onReload: () => {},
        onGoHome: () => {},
      },
    });
    expect(body).not.toMatch(/webdav|webdavUrl|webdav-endpoint|Configurar NAS|\bNAS\b|copias autom[aá]ticas/i);
  });

  it('UI sources and types do not contain unwired webdavUrl state', async () => {
    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readFileSync: (path: string, enc: 'utf8') => string;
    };
    const files = [
      './views/SettingsView.svelte',
      './types.ts',
      '../../web-pwa/src/components/WebSettings.svelte',
    ];
    for (const rel of files) {
      const src = fs.readFileSync(new URL(rel, import.meta.url).pathname, 'utf8');
      expect(src).not.toMatch(/webdavUrl|webdav-endpoint|Configurar NAS/i);
    }
  });
});
