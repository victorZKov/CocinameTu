import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

const OFL_FONT_LICENSES = [
  'OFL-Baloo2.txt',
  'OFL-PlusJakartaSans.txt',
  'OFL-JetBrainsMono.txt',
  'OFL-GochiHand.txt',
] as const;

export const SW_HASH_PLACEHOLDER = '__SW_BUILD_HASH__';
export const SW_PRECACHE_PLACEHOLDER = "/* __SW_PRECACHE_URLS__ */ ['/', '/manifest.webmanifest']";
const PRECACHE_ASSET_RE = /^assets\/.+\.(?:js|css|wasm|woff2)$/;

function collectFilesRecursively(rootDir: string, currentDir = rootDir): string[] {
  const entries = fs.readdirSync(currentDir, { withFileTypes: true });
  const files: string[] = [];
  for (const entry of entries) {
    const absPath = path.join(currentDir, entry.name);
    if (entry.isDirectory()) {
      files.push(...collectFilesRecursively(rootDir, absPath));
    } else if (entry.isFile()) {
      const relPath = path.relative(rootDir, absPath).split(path.sep).join('/');
      if (relPath !== 'sw.js' && !relPath.endsWith('.DS_Store')) {
        files.push(relPath);
      }
    }
  }
  return files.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

export function computeBuildVersion(distDir: string): {
  buildHash: string;
  precacheUrls: string[];
} {
  const relFiles = collectFilesRecursively(distDir);
  const hash = crypto.createHash('sha256');
  const precacheUrls = ['/', '/manifest.webmanifest'];

  for (const relPath of relFiles) {
    const bytes = fs.readFileSync(path.join(distDir, relPath));
    hash.update(relPath);
    hash.update('\0');
    hash.update(bytes);
    if (PRECACHE_ASSET_RE.test(relPath)) {
      precacheUrls.push(`/${relPath}`);
    }
  }

  return {
    buildHash: hash.digest('hex').slice(0, 16),
    precacheUrls,
  };
}

export function renderServiceWorker(
  swTemplate: string,
  buildHash: string,
  precacheUrls: readonly string[],
): string {
  if (!swTemplate.includes(SW_HASH_PLACEHOLDER)) {
    throw new Error(`Falta el marcador ${SW_HASH_PLACEHOLDER} en sw.js`);
  }
  if (!swTemplate.includes(SW_PRECACHE_PLACEHOLDER)) {
    throw new Error(`Falta el marcador ${SW_PRECACHE_PLACEHOLDER} en sw.js`);
  }
  return swTemplate
    .replaceAll(SW_HASH_PLACEHOLDER, buildHash)
    .replace(SW_PRECACHE_PLACEHOLDER, JSON.stringify(precacheUrls));
}

export function injectServiceWorkerVersion(distDir: string): {
  buildHash: string;
  precacheUrls: string[];
  swContent: string;
} {
  const swPath = path.join(distDir, 'sw.js');
  const template = fs.readFileSync(swPath, 'utf8');
  const { buildHash, precacheUrls } = computeBuildVersion(distDir);
  const swContent = renderServiceWorker(template, buildHash, precacheUrls);
  fs.writeFileSync(swPath, swContent, 'utf8');
  return { buildHash, precacheUrls, swContent };
}

function copyBundledFontLicenses(): Plugin {
  return {
    name: 'copy-bundled-ofl-font-licenses',
    generateBundle() {
      for (const file of OFL_FONT_LICENSES) {
        const srcUrl = new URL(`../ui-shared/assets/fonts/${file}`, import.meta.url);
        this.emitFile({
          type: 'asset',
          fileName: `assets/fonts/${file}`,
          source: fs.readFileSync(srcUrl, 'utf8'),
        });
      }
    },
  };
}

export function serviceWorkerVersionPlugin(): Plugin {
  let outDir = 'dist';
  let isBuild = false;
  return {
    name: 'inject-sw-build-version',
    configResolved(config) {
      isBuild = config.command === 'build';
      outDir = path.resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      if (!isBuild) return;
      const swPath = path.join(outDir, 'sw.js');
      if (fs.existsSync(swPath)) {
        injectServiceWorkerVersion(outDir);
      }
    },
  };
}

export default defineConfig({
  plugins: [svelte(), copyBundledFontLicenses(), serviceWorkerVersionPlugin()],
  build: {
    target: 'es2022',
    outDir: 'dist',
    emptyOutDir: true,
  },
});
