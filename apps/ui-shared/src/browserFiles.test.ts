import { describe, expect, it, vi } from 'vitest';
import { decodeBase64ToBytes, deliverFile } from './browserFiles.js';

describe('decodeBase64ToBytes', () => {
  it('decodes standard base64 with and without padding', () => {
    expect(Array.from(decodeBase64ToBytes('SG9sYQ=='))).toEqual([72, 111, 108, 97]);
    expect(Array.from(decodeBase64ToBytes('SG9sYQ'))).toEqual([72, 111, 108, 97]);
    expect(Array.from(decodeBase64ToBytes('AQID'))).toEqual([1, 2, 3]);
  });

  it('decodes base64url characters (- and _) without padding', () => {
    // [251, 255, 191] -> standard "+/+/" -> base64url "-_-_"
    expect(Array.from(decodeBase64ToBytes('-_-_'))).toEqual([251, 255, 191]);
    // [251, 239] -> standard "++8=" -> base64url "--8"
    expect(Array.from(decodeBase64ToBytes('--8'))).toEqual([251, 239]);
  });

  it('returns an empty Uint8Array for empty input', () => {
    expect(decodeBase64ToBytes('')).toEqual(new Uint8Array(0));
  });
});

describe('deliverFile', () => {
  it('prefers backend.saveExportedFile on desktop and returns the saved path', async () => {
    const saveExportedFile = vi.fn().mockResolvedValue('/Users/familia/Downloads/libro-paginas.pdf');
    const shareFile = vi.fn().mockResolvedValue(undefined);
    const result = await deliverFile(
      { saveExportedFile, shareFile },
      'libro-paginas.pdf',
      'JVBERi0xLjc=',
      'application/pdf',
    );
    expect(saveExportedFile).toHaveBeenCalledTimes(1);
    expect(saveExportedFile).toHaveBeenCalledWith(
      'libro-paginas.pdf',
      'application/pdf',
      'JVBERi0xLjc=',
    );
    expect(shareFile).not.toHaveBeenCalled();
    expect(result).toEqual({
      saved: true,
      savedPath: '/Users/familia/Downloads/libro-paginas.pdf',
    });
  });

  it('returns saved: false when desktop native save is cancelled', async () => {
    const saveExportedFile = vi.fn().mockResolvedValue(null);
    const result = await deliverFile(
      { saveExportedFile },
      'copia.cocina',
      'Q09DSU5BMQ==',
      'application/vnd.cocinametu.bundle',
    );
    expect(result).toEqual({ saved: false, savedPath: null });
  });

  it('delegates to backend.shareFile when available on mobile', async () => {
    const shareFile = vi.fn().mockResolvedValue(undefined);
    const result = await deliverFile(
      { shareFile },
      'receta.cocina',
      'Q09DSU5BMQ==',
      'application/octet-stream',
    );
    expect(shareFile).toHaveBeenCalledTimes(1);
    expect(shareFile).toHaveBeenCalledWith(
      'receta.cocina',
      'application/octet-stream',
      'Q09DSU5BMQ==',
    );
    expect(result).toEqual({ saved: true, savedPath: null });
  });

  it('falls back to browser download when neither saveExportedFile nor shareFile is present', async () => {
    const origDoc = globalThis.document;
    const origCreateObjectURL = URL.createObjectURL;
    const origRevokeObjectURL = URL.revokeObjectURL;

    const click = vi.fn();
    const remove = vi.fn();
    const appendChild = vi.fn();
    const anchor = { href: '', download: '', click, remove };

    globalThis.document = {
      createElement: vi.fn(() => anchor),
      body: { appendChild },
    } as unknown as Document;
    URL.createObjectURL = vi.fn(() => 'blob:mock-url');
    URL.revokeObjectURL = vi.fn();

    try {
      const result = await deliverFile({}, 'libro-tapa.pdf', 'JVBERi0=', 'application/pdf');
      expect(appendChild).toHaveBeenCalledWith(anchor);
      expect(anchor.download).toBe('libro-tapa.pdf');
      expect(anchor.href).toBe('blob:mock-url');
      expect(click).toHaveBeenCalledTimes(1);
      expect(remove).toHaveBeenCalledTimes(1);
      expect(result).toEqual({ saved: true, savedPath: null });
    } finally {
      globalThis.document = origDoc;
      URL.createObjectURL = origCreateObjectURL;
      URL.revokeObjectURL = origRevokeObjectURL;
    }
  });
});
