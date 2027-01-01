import { svelte } from '@sveltejs/vite-plugin-svelte';
import type { Component } from 'svelte';
import { render } from 'svelte/server';
import { createServer } from 'vite';
import { afterAll, describe, expect, it, vi } from 'vitest';
import type { RecetarioBackend } from './types.js';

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

describe('UI-31: AddRecipeView starts with empty fields and disabled submit', () => {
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

  it('paste and photo text modes start empty without a preloaded example recipe and keep submit disabled', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('./views/AddRecipeView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const backend = makeBackendStub();
    for (const [way, step] of [
      ['paste', 0],
      ['photo', 1],
    ] as const) {
      const { body } = render(mod.default, {
        props: {
          backend,
          ways: ['photo', 'write', 'paste'],
          way,
          step,
          onGo: () => {},
          onReceive: () => {},
          onBack: () => {},
          onSaved: () => {},
        },
      });

      expect(body).toMatch(/<textarea[^>]*id="w-text"[^>]*><\/textarea>/);
      expect(body).not.toContain('Bizcocho casero');
      expect(body).toMatch(/<button[^>]*type="submit"[^>]*disabled=""/);
    }
  });

  it('web URL mode starts empty with submit disabled', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('./views/AddRecipeView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const { body } = render(mod.default, {
      props: {
        backend: makeBackendStub(),
        ways: ['write', 'web'],
        way: 'web',
        step: 0,
        onGo: () => {},
        onReceive: () => {},
        onBack: () => {},
        onSaved: () => {},
      },
    });

    expect(body).toMatch(/<input[^>]*id="w-web"[^>]*value=""/);
    expect(body).toMatch(/<button[^>]*type="submit"[^>]*disabled=""/);
  });

  it('guided write mode starts empty on title, ingredients, and steps with submit disabled', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('./views/AddRecipeView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const backend = makeBackendStub();

    const step0 = render(mod.default, {
      props: {
        backend,
        ways: ['write', 'paste'],
        way: 'write',
        step: 0,
        onGo: () => {},
        onReceive: () => {},
        onBack: () => {},
        onSaved: () => {},
      },
    }).body;
    expect(step0).toMatch(/<input[^>]*id="w-title"[^>]*value=""/);
    expect(step0).toMatch(/<button[^>]*type="submit"[^>]*disabled=""/);

    const step2 = render(mod.default, {
      props: {
        backend,
        ways: ['write', 'paste'],
        way: 'write',
        step: 2,
        onGo: () => {},
        onReceive: () => {},
        onBack: () => {},
        onSaved: () => {},
      },
    }).body;
    expect(step2).toMatch(/<textarea[^>]*id="w-ing"[^>]*><\/textarea>/);
    expect(step2).toMatch(/<button[^>]*type="submit"[^>]*disabled=""/);

    const step3 = render(mod.default, {
      props: {
        backend,
        ways: ['write', 'paste'],
        way: 'write',
        step: 3,
        onGo: () => {},
        onReceive: () => {},
        onBack: () => {},
        onSaved: () => {},
      },
    }).body;
    expect(step3).toMatch(/<textarea[^>]*id="w-steps"[^>]*><\/textarea>/);
    expect(step3).toMatch(/<button[^>]*type="submit"[^>]*disabled=""/);
  });
});
