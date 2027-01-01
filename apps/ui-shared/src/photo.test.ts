import { afterEach, describe, expect, it, vi } from 'vitest';
import { MAX_PHOTO_BYTES, photoToJpeg } from './photo.js';

const originalDocument = globalThis.document;
const originalImage = globalThis.Image;
const originalCreateImageBitmap = (globalThis as Record<string, unknown>).createImageBitmap;
const originalCreateObjectURL = URL.createObjectURL;
const originalRevokeObjectURL = URL.revokeObjectURL;

afterEach(() => {
  const g = globalThis as Record<string, unknown>;
  if (originalDocument === undefined) delete g.document;
  else globalThis.document = originalDocument;

  if (originalImage === undefined) delete g.Image;
  else globalThis.Image = originalImage;

  if (originalCreateImageBitmap === undefined) delete g.createImageBitmap;
  else g.createImageBitmap = originalCreateImageBitmap;

  URL.createObjectURL = originalCreateObjectURL;
  URL.revokeObjectURL = originalRevokeObjectURL;
  vi.restoreAllMocks();
});

function installPhotoMocks(options: {
  bitmapWidth?: number;
  bitmapHeight?: number;
  failBitmap?: boolean;
  imageWidth?: number;
  imageHeight?: number;
  failImageDecode?: boolean;
  toDataURL: (mime: string, quality?: number) => string;
}) {
  const canvases: Array<{ width: number; height: number }> = [];
  const qualities: Array<number | undefined> = [];
  const bitmapClose = vi.fn();

  (globalThis as Record<string, unknown>).createImageBitmap = vi.fn(async () => {
    if (options.failBitmap) throw new Error('decode failed');
    return {
      width: options.bitmapWidth ?? 1200,
      height: options.bitmapHeight ?? 900,
      close: bitmapClose,
    };
  });

  URL.createObjectURL = vi.fn(() => 'blob:mock-photo');
  URL.revokeObjectURL = vi.fn();

  class MockImage {
    naturalWidth = options.imageWidth ?? 0;
    naturalHeight = options.imageHeight ?? 0;
    width = 0;
    height = 0;
    src = '';
    async decode(): Promise<void> {
      if (options.failImageDecode) throw new Error('bad img');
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
        toDataURL: (mime: string, quality?: number) => {
          qualities.push(quality);
          return options.toDataURL(mime, quality);
        },
      };
      canvases.push(canvas);
      return canvas as unknown as HTMLCanvasElement;
    },
  } as unknown as Document;

  return { canvases, qualities, bitmapClose };
}

function makeFile(content: Uint8Array<ArrayBuffer>, name: string, type: string): File {
  return new File([content], name, { type });
}

describe('UI-35: photoToJpeg downscale, byte cap, and invalid image rejection', () => {
  it('downscales oversized images to <= 1600px on the longest side and preserves small images', async () => {
    const { canvases, bitmapClose } = installPhotoMocks({
      bitmapWidth: 4000,
      bitmapHeight: 3000,
      toDataURL: () => 'data:image/jpeg;base64,/9j/4AAQ',
    });

    const large = makeFile(new Uint8Array([0xff, 0xd8, 0xff]), 'large.jpg', 'image/jpeg');
    const result = await photoToJpeg(large);

    expect(result).toBe('data:image/jpeg;base64,/9j/4AAQ');
    expect(canvases[0]?.width).toBe(1600);
    expect(canvases[0]?.height).toBe(1200);
    expect(Math.max(canvases[0]!.width, canvases[0]!.height)).toBeLessThanOrEqual(1600);
    expect(bitmapClose).toHaveBeenCalledTimes(1);

    const smallMock = installPhotoMocks({
      bitmapWidth: 800,
      bitmapHeight: 600,
      toDataURL: () => 'data:image/jpeg;base64,/9j/4AAQ',
    });
    const small = makeFile(new Uint8Array([1, 2, 3]), 'small.png', 'image/png');
    await photoToJpeg(small, 1600);
    expect(smallMock.canvases[0]?.width).toBe(800);
    expect(smallMock.canvases[0]?.height).toBe(600);
  });

  it('reduces JPEG quality in steps when encoded output exceeds 512 KiB', async () => {
    // 700_000 base64 chars -> 525_000 decoded bytes (> 512 * 1024 = 524_288).
    const oversized = 'data:image/jpeg;base64,' + 'A'.repeat(700_000);
    const fits = 'data:image/jpeg;base64,' + 'A'.repeat(120_000);

    const { qualities } = installPhotoMocks({
      bitmapWidth: 3200,
      bitmapHeight: 2400,
      toDataURL: (_mime, quality) => ((quality ?? 1) <= 0.64 ? fits : oversized),
    });

    const file = makeFile(new Uint8Array([0xff, 0xd8, 0xff]), 'photo.jpg', 'image/jpeg');
    const out = await photoToJpeg(file, 1600);

    expect(out).toBe(fits);
    expect(qualities).toEqual([0.88, 0.76, 0.64]);
    expect(MAX_PHOTO_BYTES).toBe(512 * 1024);
  });

  it('fails with a clear error if output still exceeds 512 KiB at lowest JPEG quality', async () => {
    const alwaysOversized = 'data:image/jpeg;base64,' + 'A'.repeat(720_000);
    const { qualities } = installPhotoMocks({
      bitmapWidth: 2000,
      bitmapHeight: 2000,
      toDataURL: () => alwaysOversized,
    });

    const file = makeFile(new Uint8Array([0xff, 0xd8, 0xff]), 'huge.jpg', 'image/jpeg');
    await expect(photoToJpeg(file, 1600)).rejects.toThrow(/demasiado/i);
    expect(qualities.length).toBeGreaterThanOrEqual(4);
  });

  it('rejects non-image, empty, corrupt, and zero-dimension files with a clear error', async () => {
    installPhotoMocks({
      failBitmap: true,
      failImageDecode: true,
      toDataURL: () => 'data:image/jpeg;base64,/9j/4AAQ',
    });

    // Non-image MIME type
    await expect(
      photoToJpeg(makeFile(new Uint8Array([1, 2, 3]), 'notes.txt', 'text/plain')),
    ).rejects.toThrow(/No se ha podido abrir la foto/);

    // Empty file
    await expect(
      photoToJpeg(makeFile(new Uint8Array(0), 'empty.jpg', 'image/jpeg')),
    ).rejects.toThrow(/No se ha podido abrir la foto/);

    // Corrupt image bytes where both decoders fail
    await expect(
      photoToJpeg(makeFile(new Uint8Array([0, 1, 2, 3]), 'corrupt.jpg', 'image/jpeg')),
    ).rejects.toThrow(/No se ha podido abrir la foto/);

    // Zero dimensions
    installPhotoMocks({
      bitmapWidth: 0,
      bitmapHeight: 0,
      toDataURL: () => 'data:image/jpeg;base64,/9j/4AAQ',
    });
    await expect(
      photoToJpeg(makeFile(new Uint8Array([1, 2, 3]), 'zero.jpg', 'image/jpeg')),
    ).rejects.toThrow(/No se ha podido abrir la foto/);
  });
});
