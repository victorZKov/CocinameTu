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
});
