import { svelte } from '@sveltejs/vite-plugin-svelte';
import type { Component } from 'svelte';
import { render } from 'svelte/server';
import { createServer } from 'vite';
import { afterAll, describe, expect, it } from 'vitest';

type AnySvelteComponent = Component<Record<string, unknown>>;

describe('UI-20: PublicMailboxSubmitView has no fake photo input', () => {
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

  it('renders without any file input or unsubmitted photo promise', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('../../web-pwa/src/routes/PublicMailboxSubmitView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const { body } = render(mod.default, {
      props: { backend: {} as never, boxId: 'libro', fragmentHash: '#k', onGo: () => {} },
    });

    expect(body).toContain('Abriendo la invitación…');
    expect(body).not.toMatch(/<input\b/i);
    expect(body).not.toMatch(/type\s*=\s*["']?file["']?/i);
    expect(body).not.toMatch(/photo-preview|adjuntar|fotograf|foto/i);
  });

  it('source code does not define a file input or FileReader preview', async () => {
    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readFileSync: (path: string, enc: 'utf8') => string;
    };
    const src = fs.readFileSync(
      new URL('../../web-pwa/src/routes/PublicMailboxSubmitView.svelte', import.meta.url).pathname,
      'utf8',
    );
    expect(src).not.toMatch(/type\s*=\s*["']file["']/);
    expect(src).not.toContain('FileReader');
    expect(src).not.toContain('photoPreviewUrl');
  });
});
