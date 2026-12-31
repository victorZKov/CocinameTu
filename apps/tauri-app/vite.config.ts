import fs from 'node:fs';
import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

const OFL_FONT_LICENSES = [
  'OFL-Fraunces.txt',
  'OFL-PlusJakartaSans.txt',
  'OFL-JetBrainsMono.txt',
] as const;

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

export default defineConfig({
  plugins: [svelte(), copyBundledFontLicenses()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
  },
  build: {
    target: 'es2022',
    outDir: 'dist',
    emptyOutDir: true,
  },
});
