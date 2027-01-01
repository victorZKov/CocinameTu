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
  it('delegates to backend.shareFile when available', async () => {
    const shareFile = vi.fn().mockResolvedValue(undefined);
    await deliverFile({ shareFile }, 'receta.cocina', 'Q09DSU5BMQ==', 'application/octet-stream');
    expect(shareFile).toHaveBeenCalledTimes(1);
    expect(shareFile).toHaveBeenCalledWith(
      'receta.cocina',
      'application/octet-stream',
      'Q09DSU5BMQ==',
    );
  });
});
