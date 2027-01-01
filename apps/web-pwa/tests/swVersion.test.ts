import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { build as viteBuild } from 'vite';
import { afterEach, describe, expect, it } from 'vitest';
import {
  SW_HASH_PLACEHOLDER,
  SW_PRECACHE_PLACEHOLDER,
  injectServiceWorkerVersion,
  serviceWorkerVersionPlugin,
} from '../vite.config.js';

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe('service worker build version injection', () => {
  it('injects a deterministic real build hash and precache list that change when assets change', () => {
    const swTemplate = fs.readFileSync(
      path.resolve(import.meta.dirname, '../public/sw.js'),
      'utf8',
    );
    const distA = makeTempDir('sw-dist-a-');
    fs.mkdirSync(path.join(distA, 'assets'), { recursive: true });
    fs.writeFileSync(path.join(distA, 'index.html'), '<html><body>v1</body></html>');
    fs.writeFileSync(path.join(distA, 'manifest.webmanifest'), '{"name":"CocinameTu"}');
    fs.writeFileSync(path.join(distA, 'assets/app-aaa.js'), 'console.log("v1");');
    fs.writeFileSync(path.join(distA, 'assets/style-aaa.css'), 'body{color:black}');
    fs.writeFileSync(path.join(distA, 'sw.js'), swTemplate);

    const first = injectServiceWorkerVersion(distA);
    expect(first.buildHash).toMatch(/^[0-9a-f]{16}$/);
    expect(first.swContent).toContain(`const CACHE_NAME = 'cocinametu-offline-${first.buildHash}'`);
    expect(first.swContent).not.toContain(SW_HASH_PLACEHOLDER);
    expect(first.swContent).not.toContain(SW_PRECACHE_PLACEHOLDER);
    expect(first.swContent).toContain('/assets/app-aaa.js');
    expect(first.swContent).toContain('/assets/style-aaa.css');

    // Re-running with the exact same assets is deterministic.
    fs.writeFileSync(path.join(distA, 'sw.js'), swTemplate);
    const second = injectServiceWorkerVersion(distA);
    expect(second.buildHash).toBe(first.buildHash);
    expect(second.swContent).toBe(first.swContent);

    // Changing any asset changes both the hash and the emitted sw.js bytes.
    fs.writeFileSync(path.join(distA, 'assets/app-aaa.js'), 'console.log("v2");');
    fs.writeFileSync(path.join(distA, 'sw.js'), swTemplate);
    const third = injectServiceWorkerVersion(distA);
    expect(third.buildHash).not.toBe(first.buildHash);
    expect(third.swContent).not.toBe(first.swContent);
  });

  it('produces distinct sw.js bytes on Vite builds when bundle assets change and deletes old caches on activate', async () => {
    const swTemplate = fs.readFileSync(
      path.resolve(import.meta.dirname, '../public/sw.js'),
      'utf8',
    );
    const root = makeTempDir('sw-vite-');
    fs.mkdirSync(path.join(root, 'public'), { recursive: true });
    fs.writeFileSync(path.join(root, 'public/sw.js'), swTemplate);
    fs.writeFileSync(path.join(root, 'public/manifest.webmanifest'), '{"name":"CocinameTu"}');
    fs.writeFileSync(path.join(root, 'entry.js'), 'export const version = "v1";\nconsole.log(version);');
    fs.writeFileSync(
      path.join(root, 'index.html'),
      '<!doctype html><html><body><script type="module" src="/entry.js"></script></body></html>',
    );

    const outDir = path.join(root, 'dist');
    await viteBuild({
      root,
      configFile: false,
      logLevel: 'silent',
      plugins: [serviceWorkerVersionPlugin()],
      build: { outDir, emptyOutDir: true },
    });

    const swBuild1 = fs.readFileSync(path.join(outDir, 'sw.js'), 'utf8');
    const match1 = /const CACHE_NAME = 'cocinametu-offline-([0-9a-f]{16})';/.exec(swBuild1);
    expect(match1?.[1]).toBeTruthy();
    expect(swBuild1).not.toContain(SW_HASH_PLACEHOLDER);

    fs.writeFileSync(path.join(root, 'entry.js'), 'export const version = "v2";\nconsole.log(version);');
    await viteBuild({
      root,
      configFile: false,
      logLevel: 'silent',
      plugins: [serviceWorkerVersionPlugin()],
      build: { outDir, emptyOutDir: true },
    });

    const swBuild2 = fs.readFileSync(path.join(outDir, 'sw.js'), 'utf8');
    const match2 = /const CACHE_NAME = 'cocinametu-offline-([0-9a-f]{16})';/.exec(swBuild2);
    expect(match2?.[1]).toBeTruthy();
    expect(match2?.[1]).not.toBe(match1?.[1]);
    expect(swBuild2).not.toBe(swBuild1);

    // Verify activate handler deletes stale caches and claims clients.
    const deleted: string[] = [];
    let claimed = false;
    const fakeSelf = {
      location: { origin: 'https://cocinametu.es' },
      addEventListener: () => undefined,
      skipWaiting: () => undefined,
      clients: {
        claim: async () => {
          claimed = true;
        },
        matchAll: async () => [],
      },
    };
    const fakeCaches = {
      keys: async () => [
        'cocinametu-offline-v1',
        `cocinametu-offline-${match1?.[1]}`,
        `cocinametu-offline-${match2?.[1]}`,
      ],
      delete: async (key: string) => {
        deleted.push(key);
        return true;
      },
    };

    const runSwActivate = new Function('self', 'caches', `${swBuild2}\nreturn activate();`);
    await runSwActivate(fakeSelf, fakeCaches);
    expect(claimed).toBe(true);
    expect(deleted).toEqual(['cocinametu-offline-v1', `cocinametu-offline-${match1?.[1]}`]);
  });

  it('stores the front page but never mailbox or shared recipe pages', async () => {
    const sw = fs.readFileSync(path.resolve(import.meta.dirname, '../public/sw.js'), 'utf8');
    const puts: string[] = [];
    type FetchEvent = {
      request: { method: string; mode: string; url: string };
      respondWith: (resp: Promise<unknown>) => void;
      waitUntil: (work: Promise<unknown>) => void;
    };
    const handlers: Record<string, (event: FetchEvent) => void> = {};
    const fakeSelf = {
      location: { origin: 'https://cocinametu.es' },
      addEventListener: (name: string, handler: (event: FetchEvent) => void) => {
        handlers[name] = handler;
      },
    };
    let current = '';
    const fakeCaches = {
      open: async () => ({
        put: async () => {
          puts.push(current);
        },
      }),
    };
    const fakeFetch = async () => ({ ok: true, clone: () => ({}) });
    new Function('self', 'caches', 'fetch', sw)(fakeSelf, fakeCaches, fakeFetch);

    for (const target of ['/', '/m/caja-1#huella', '/s/receta-1#clave', '/mi-pagina']) {
      current = target;
      const pending: Promise<unknown>[] = [];
      handlers.fetch?.({
        request: { method: 'GET', mode: 'navigate', url: `https://cocinametu.es${target}` },
        respondWith: (resp) => pending.push(resp),
        waitUntil: (work) => pending.push(work),
      });
      await pending[0];
      await Promise.all(pending);
    }
    expect(puts).toEqual(['/', '/mi-pagina']);
  });
});
