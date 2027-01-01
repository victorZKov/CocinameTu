import { describe, expect, it, vi } from 'vitest';
import type { RecipeCardItem } from '@recetario/ui-shared';
import { WasmPwaBackend } from './wasmBackend.js';

function sampleCard(id: string, title: string): RecipeCardItem {
  return {
    doc: {
      schema_version: 1,
      id,
      title,
      author_note: null,
      servings_base: 4,
      prep_minutes: 10,
      cook_minutes: 15,
      difficulty: 'easy',
      category: 'main',
      flavors: { sweet: 1, salty: 2, sour: 0, bitter: 0, umami: 2, spicy: 0 },
      ingredients: [],
      steps: [],
    },
    slug: 'croquetas-abuela',
    total_minutes: 25,
    dietary_flags: [],
    times_cooked: 0,
    family_rating: null,
    cover_data_url: null,
    variant_of_recipe_id: null,
  };
}

describe('share link upload privacy (issue #79)', () => {
  it('sends public_hint_title inside FormData body and omits it from POST /v1/share URL query', async () => {
    const calls: Array<{ url: string; init?: RequestInit }> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      calls.push({ url, init });
      return new Response(
        JSON.stringify({
          id: '0123456789abcdef0123456789abcdef',
          expires_at_unix: 1_900_000_000,
          revocable: true,
          public_hint_title: 'Croquetas de la abuela Carmen',
        }),
        { status: 201, headers: { 'content-type': 'application/json' } },
      );
    });

    const card = sampleCard('recipe-1', 'Croquetas de la abuela Carmen');
    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      readSavedPersistenceMode: () => 'remember_encrypted',
      savePersistenceMode: vi.fn(),
      getOrCreateDeviceWrapToken: () => '0'.repeat(64),
      readEncryptedVaultBytes: async () => new Uint8Array([1, 2, 3]),
      writeEncryptedVaultBytes: async () => undefined,
      openDeviceVault: () =>
        JSON.stringify({
          channel_id: 'local-standalone',
          device_label: 'web',
          recipes_json: JSON.stringify([card]),
        }),
      decodeBase64Url: () => new Uint8Array(64).fill(7),
      sealShareLink: () =>
        JSON.stringify({
          opaque_blob_b64: 'AQID',
          fragment_key_b64: 'ZmFrZV9rZXk',
          delete_secret_b64: 'ZGVsZXRlX3NlY3JldA',
          delete_hash_b64: 'ZGVsZXRlX2hhc2g',
          byte_length: 64,
          public_hint_title: 'Croquetas de la abuela Carmen',
          label: 'Croquetas de la abuela Carmen',
          recipe_ids: ['recipe-1'],
          recipe_count: 1,
        }),
      fetchImpl: fetchMock as unknown as typeof fetch,
    });

    const result = await backend.createShareLink({
      recipe_ids: ['recipe-1'],
      bundle_title: null,
      shared_by: null,
      covers: {},
      public_preview: true,
    });

    expect(calls).toHaveLength(1);
    const call = calls[0];
    expect(call?.url).toBe('/v1/share?delete_hash=ZGVsZXRlX2hhc2g');
    expect(call?.url).not.toContain('public_hint_title');
    expect(call?.init?.method).toBe('POST');
    expect(call?.init?.body).toBeInstanceOf(FormData);
    const form = call?.init?.body as FormData;
    expect(form.get('public_hint_title')).toBe('Croquetas de la abuela Carmen');
    expect(form.get('blob')).toBeInstanceOf(Blob);
    expect(result.public_hint_title).toBe('Croquetas de la abuela Carmen');
  });
});
