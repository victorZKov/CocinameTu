import { describe, expect, it } from 'vitest';
import { userMessage } from './userMessage.js';

describe('userMessage', () => {
  const FALLBACK = 'Ha ocurrido un problema inesperado.';

  it('returns detail.message for Tauri sharing boundary errors', () => {
    const err = { kind: 'sharing', detail: { message: 'El enlace ha caducado.' } };
    expect(userMessage(err, FALLBACK)).toBe('El enlace ha caducado.');
  });

  it('returns trimmed message for plain Error instances', () => {
    expect(userMessage(new Error('  Contraseña incorrecta.  '), FALLBACK)).toBe(
      'Contraseña incorrecta.',
    );
  });

  it('falls back for empty Error messages or serialized JSON payloads', () => {
    expect(userMessage(new Error('   '), FALLBACK)).toBe(FALLBACK);
    expect(userMessage(new Error('{"kind":"crypto","detail":"bad key"}'), FALLBACK)).toBe(
      FALLBACK,
    );
  });

  it('falls back for browser-native Error subclasses and non-sharing values', () => {
    expect(userMessage(new TypeError('Failed to fetch'), FALLBACK)).toBe(FALLBACK);
    expect(userMessage(new RangeError('out of range'), FALLBACK)).toBe(FALLBACK);
    expect(userMessage({ kind: 'db', detail: { message: 'sqlite error' } }, FALLBACK)).toBe(
      FALLBACK,
    );
    expect(userMessage('plain string', FALLBACK)).toBe(FALLBACK);
    expect(userMessage(null, FALLBACK)).toBe(FALLBACK);
  });

  it('prefers specific user-facing Tauri error messages over caller fallback', () => {
    const restoreFallback = 'No se ha podido restaurar la copia de seguridad.';

    expect(userMessage({ kind: 'backup_passphrase_required' }, restoreFallback)).toBe(
      'Esta copia tiene contraseña. Escríbela para poder restaurarla.',
    );
    expect(userMessage({ kind: 'backup_wrong_passphrase' }, restoreFallback)).toBe(
      'La contraseña de la copia no es correcta. Inténtalo de nuevo.',
    );
    expect(userMessage({ kind: 'backup_not_encrypted' }, restoreFallback)).toBe(
      'Esta copia no tiene contraseña. Si la tuya la tenía, este archivo no es tu copia. Para restaurarla de todos modos, borra la contraseña y vuelve a intentarlo.',
    );
    expect(
      userMessage({ kind: 'backup_corrupted', detail: 'bad magic' }, restoreFallback),
    ).toBe('Ese archivo de copia de seguridad está dañado o no es válido.');
    expect(userMessage({ kind: 'native_image_ocr_unavailable_on_desktop' }, restoreFallback)).toBe(
      'La lectura de fotos con cámara solo está disponible en iPhone y Android. En este dispositivo puedes pegar el texto o traer la receta de una página web.',
    );
    expect(
      userMessage(JSON.stringify({ kind: 'backup_wrong_passphrase' }), restoreFallback),
    ).toBe('La contraseña de la copia no es correcta. Inténtalo de nuevo.');

    // Generic kinds still prefer the caller's contextual fallback when provided.
    expect(userMessage({ kind: 'crypto_or_backup', detail: 'io' }, restoreFallback)).toBe(
      restoreFallback,
    );
    expect(userMessage({ kind: 'domain', detail: 'invalid' }, restoreFallback)).toBe(
      restoreFallback,
    );
  });
});
