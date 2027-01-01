import { afterEach, describe, expect, it, vi } from 'vitest';
import { prepareCoverForSharing } from './sharePhoto.js';

const originalDocument = globalThis.document;
const originalImage = globalThis.Image;

afterEach(() => {
  if (originalDocument === undefined) {
    delete (globalThis as { document?: Document }).document;
  } else {
    globalThis.document = originalDocument;
  }
  if (originalImage === undefined) {
    delete (globalThis as { Image?: typeof Image }).Image;
  } else {
    globalThis.Image = originalImage;
  }
  vi.restoreAllMocks();
});

function installMockDom(options: {
  naturalWidth: number;
  naturalHeight: number;
  shouldFailLoad?: boolean;
  toDataURL: (mime: string, quality?: number) => string;
}): { canvases: Array<{ width: number; height: number }> } {
  const canvases: Array<{ width: number; height: number }> = [];

  class MockImage {
    naturalWidth = options.naturalWidth;
    naturalHeight = options.naturalHeight;
    onload: (() => void) | null = null;
    onerror: (() => void) | null = null;
    set src(_value: string) {
      queueMicrotask(() => {
        if (options.shouldFailLoad) {
          this.onerror?.();
        } else {
          this.onload?.();
        }
      });
    }
  }

  globalThis.Image = MockImage as unknown as typeof Image;
  globalThis.document = {
    createElement: (tag: string) => {
      if (tag !== 'canvas') throw new Error(`Unexpected tag: ${tag}`);
      const canvas = {
        width: 0,
        height: 0,
        getContext: () => ({
          fillStyle: '',
          fillRect: vi.fn(),
          drawImage: vi.fn(),
        }),
        toDataURL: (mime: string, quality?: number) => options.toDataURL(mime, quality),
      };
      canvases.push(canvas);
      return canvas as unknown as HTMLCanvasElement;
    },
  } as unknown as Document;

  return { canvases };
}

describe('prepareCoverForSharing', () => {
  it('returns null when document is unavailable (non-DOM environment)', async () => {
    delete (globalThis as { document?: Document }).document;
    await expect(prepareCoverForSharing('data:image/png;base64,AA==')).resolves.toBeNull();
  });

  it('returns null when image fails to load or has zero dimensions', async () => {
    installMockDom({
      naturalWidth: 800,
      naturalHeight: 600,
      shouldFailLoad: true,
      toDataURL: () => 'data:image/webp;base64,AA==',
    });
    await expect(prepareCoverForSharing('data:image/png;base64,bad')).resolves.toBeNull();

    installMockDom({
      naturalWidth: 0,
      naturalHeight: 0,
      toDataURL: () => 'data:image/webp;base64,AA==',
    });
    await expect(prepareCoverForSharing('data:image/png;base64,empty')).resolves.toBeNull();
  });

  it('scales down large images and returns WebP data URL when supported', async () => {
    const { canvases } = installMockDom({
      naturalWidth: 2000,
      naturalHeight: 1000,
      toDataURL: (mime) =>
        mime === 'image/webp' ? 'data:image/webp;base64,UklGRh4AAABXRUJQ' : 'data:image/png;base64,AA==',
    });

    const result = await prepareCoverForSharing('data:image/jpeg;base64,/9j/4AAQ');
    expect(result).toBe('data:image/webp;base64,UklGRh4AAABXRUJQ');
    expect(canvases[0]?.width).toBe(1000);
    expect(canvases[0]?.height).toBe(500);
  });

  it('falls back to JPEG when canvas returns PNG for image/webp (WebKit behavior)', async () => {
    installMockDom({
      naturalWidth: 640,
      naturalHeight: 480,
      toDataURL: (mime) =>
        mime === 'image/webp'
          ? 'data:image/png;base64,iVBORw0KGgo='
          : 'data:image/jpeg;base64,/9j/4AAQ',
    });

    const result = await prepareCoverForSharing('data:image/png;base64,iVBORw0KGgo=');
    expect(result).toBe('data:image/jpeg;base64,/9j/4AAQ');
  });

  it('retries smaller attempts when output exceeds MAX_COVER_BYTES and returns null if all exceed', async () => {
    const oversized = 'data:image/webp;base64,' + 'A'.repeat(310_000);
    const small = 'data:image/webp;base64,UklGRh4=';
    let calls = 0;

    installMockDom({
      naturalWidth: 1600,
      naturalHeight: 1200,
      toDataURL: () => {
        calls += 1;
        return calls >= 3 ? small : oversized;
      },
    });

    await expect(prepareCoverForSharing('data:image/jpeg;base64,abc')).resolves.toBe(small);
    expect(calls).toBe(3);

    installMockDom({
      naturalWidth: 1600,
      naturalHeight: 1200,
      toDataURL: () => oversized,
    });
    await expect(prepareCoverForSharing('data:image/jpeg;base64,abc')).resolves.toBeNull();
  });
});
