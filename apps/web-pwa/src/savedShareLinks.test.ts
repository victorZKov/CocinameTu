import { describe, expect, it, vi } from 'vitest';
import type { ShareLinkView } from '@recetario/ui-shared';
import { WasmPwaBackend, type WasmPwaBackendDeps } from './wasmBackend.js';

function link(id: string, expiresAt: number): { view: ShareLinkView; delete_secret: string } {
  return {
    view: {
      share_id: id,
      share_url: `https://cocinametu.es/s/${id}#clave`,
      label: 'Paella',
      recipe_ids: ['r-1'],
      recipe_count: 1,
      public_hint_title: null,
      created_at_unix: 1,
      expires_at_unix: expiresAt,
      can_revoke: true,
    },
    delete_secret: `secreto-${id}`,
  };
}

function backendWith(
  mode: 'remember_encrypted' | 'ephemeral_ram',
  deps: Partial<WasmPwaBackendDeps> = {},
): WasmPwaBackend {
  return new WasmPwaBackend({
    ensureWasmReady: async () => undefined,
    readSavedPersistenceMode: () => mode,
    getOrCreateDeviceWrapToken: () => '0'.repeat(64),
    writeEncryptedVaultBytes: async () => undefined,
    ...deps,
  });
}

describe('share links after reloading the web', () => {
  it('restores the links that have not expired and saves the list again after revoking one', async () => {
    const later = Math.floor(Date.now() / 1000) + 3600;
    const sealDeviceVault = vi.fn<WasmPwaBackendDeps['sealDeviceVault']>(() => new Uint8Array([1]));
    const backend = backendWith('remember_encrypted', {
      readEncryptedVaultBytes: async () => new Uint8Array([1]),
      openDeviceVault: () =>
        JSON.stringify({
          recipes_json: '[]',
          share_links: [link('vivo', later), link('caducado', 1)],
        }),
      sealDeviceVault,
    });
    const fetchMock = vi.fn(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', fetchMock);

    expect((await backend.listShareLinks('r-1')).map((l) => l.share_id)).toEqual(['vivo']);
    expect(backend.forgetsShareLinksOnClose()).toBe(false);

    await backend.revokeShareLink('vivo');
    expect(fetchMock).toHaveBeenCalledWith('/v1/share/vivo', {
      method: 'DELETE',
      headers: { 'x-delete-secret': 'secreto-vivo' },
    });
    expect(sealDeviceVault.mock.calls.at(-1)?.[2]).toBe('[]');
    vi.unstubAllGlobals();
  });

  it('warns that links are forgotten when recipes are not kept in the browser', () => {
    expect(backendWith('ephemeral_ram').forgetsShareLinksOnClose()).toBe(true);
  });
});
