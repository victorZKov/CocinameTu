import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import type { RecipeCardItem } from '@recetario/ui-shared';
import VaultRecoveryBanner from './components/VaultRecoveryBanner.svelte';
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
      flavors: {
        sweet: 1,
        salty: 3,
        sour: 1,
        bitter: 0,
        umami: 2,
        spicy: 0,
      },
      ingredients: [],
      steps: [],
    },
    slug: 'receta-de-prueba',
    total_minutes: 25,
    dietary_flags: [],
    times_cooked: 0,
    family_rating: null,
    cover_data_url: null,
    variant_of_recipe_id: null,
  };
}

describe('protection of corrupt or unreadable web vault', () => {
  it('never overwrites unreadable vault bytes on open, capture, or mode change without explicit reset confirmation', async () => {
    const originalCorruptBytes = new Uint8Array([9, 8, 7, 6, 5, 4, 3, 2, 1]);
    let storedBytes: Uint8Array | null = new Uint8Array(originalCorruptBytes);

    const writeEncryptedVaultBytes = vi.fn(async (bytes: Uint8Array) => {
      storedBytes = new Uint8Array(bytes);
    });
    const wipeSavedRecipes = vi.fn(async () => {
      storedBytes = null;
    });

    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      readSavedPersistenceMode: () => 'remember_encrypted',
      savePersistenceMode: vi.fn(),
      getOrCreateDeviceWrapToken: () => '0'.repeat(64),
      readEncryptedVaultBytes: async () => (storedBytes ? new Uint8Array(storedBytes) : null),
      writeEncryptedVaultBytes,
      wipeSavedRecipes,
      wipeDeviceStorage: async () => {
        storedBytes = null;
      },
      openDeviceVault: () => {
        throw new Error('AEAD authentication failed');
      },
      sealDeviceVault: () => new Uint8Array([42, 42, 42]),
      parseOcrRecipe: () => '{"id":"new-1"}',
      buildRecipeCardJson: () => JSON.stringify(sampleCard('new-1', 'Tortilla nueva')),
    });

    const recipes = await backend.listRecipes();
    expect(recipes).toEqual([]);
    expect(backend.isVaultCorruptOrUnreadable()).toBe(true);
    expect(backend.getVaultState().vaultCorruptOrUnreadable).toBe(true);
    expect(writeEncryptedVaultBytes).not.toHaveBeenCalled();

    // Saving a recipe while unreadable must not overwrite the stored vault bytes.
    await backend.saveRecipe(sampleCard('new-1', 'Tortilla nueva').doc, 'manual');
    expect(writeEncryptedVaultBytes).not.toHaveBeenCalled();
    expect(storedBytes).toEqual(originalCorruptBytes);

    // Switching to ephemeral_ram while unreadable must be rejected so it cannot wipe the vault.
    await expect(backend.setPersistenceMode('ephemeral_ram')).rejects.toThrow(/empieza vacío/i);
    expect(wipeSavedRecipes).not.toHaveBeenCalled();
    expect(storedBytes).toEqual(originalCorruptBytes);

    // Unconfirmed reset is rejected and leaves stored bytes untouched.
    await expect(backend.resetUnreadableVault(false)).rejects.toThrow(/confirmación/i);
    expect(wipeSavedRecipes).not.toHaveBeenCalled();
    expect(storedBytes).toEqual(originalCorruptBytes);

    // Raw encrypted bytes remain downloadable intact.
    const rawCopy = await backend.readRawUnreadableVaultBytes();
    expect(rawCopy).toEqual(originalCorruptBytes);

    // Explicit confirmation clears the unreadable flag and replaces the vault.
    await backend.resetUnreadableVault(true);
    expect(wipeSavedRecipes).toHaveBeenCalledTimes(1);
    expect(writeEncryptedVaultBytes).toHaveBeenCalledTimes(1);
    expect(backend.isVaultCorruptOrUnreadable()).toBe(false);
    expect(storedBytes).toEqual(new Uint8Array([42, 42, 42]));
  });

  it('also protects the vault when decrypted payload is valid JSON but not a recipe array', async () => {
    const originalBytes = new Uint8Array([11, 22, 33, 44]);
    const writeEncryptedVaultBytes = vi.fn();

    const backend = new WasmPwaBackend({
      ensureWasmReady: async () => undefined,
      readSavedPersistenceMode: () => 'remember_encrypted',
      savePersistenceMode: vi.fn(),
      getOrCreateDeviceWrapToken: () => '0'.repeat(64),
      readEncryptedVaultBytes: async () => new Uint8Array(originalBytes),
      writeEncryptedVaultBytes,
      openDeviceVault: () =>
        JSON.stringify({
          channel_id: 'local-standalone',
          device_label: 'web',
          recipes_json: '{"unexpected":"object"}',
        }),
    });

    const recipes = await backend.listRecipes();
    expect(recipes).toEqual([]);
    expect(backend.isVaultCorruptOrUnreadable()).toBe(true);
    expect(writeEncryptedVaultBytes).not.toHaveBeenCalled();
  });

  it('renders recovery banner with retry, download raw encrypted copy, and explicit reset options', () => {
    const { body } = render(VaultRecoveryBanner, {
      props: {
        busy: false,
        error: '',
        onRetry: () => undefined,
        onDownloadRaw: () => undefined,
        onConfirmReset: () => undefined,
      },
    });
    expect(body).toContain('No se han podido abrir tus recetas guardadas');
    expect(body).toContain('Reintentar');
    expect(body).toContain('Descargar una copia');
    expect(body).toContain('Empezar vacío');
  });
});
