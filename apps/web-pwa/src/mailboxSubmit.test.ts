import { describe, expect, it, vi } from 'vitest';
import { WasmPwaBackend } from './wasmBackend.js';

const FIELDS = {
  title: 'Gazpacho',
  servings: 4,
  ingredients: '1 kg de tomates',
  steps: 'Triturar.',
  note: 'Muy frío.',
};

function setup(
  opts: {
    key?: number;
    post?: number;
    offline?: boolean;
    mismatch?: boolean;
  } = {},
) {
  const calls: Array<{ url: string; method: string }> = [];
  const built: string[] = [];
  const openVault = vi.fn(() => '');
  const backend = new WasmPwaBackend({
    ensureWasmReady: async () => undefined,
    openDeviceVault: openVault,
    buildWrittenRecipe: (fieldsJson: string) => {
      built.push(fieldsJson);
      return JSON.stringify({ title: 'Gazpacho' });
    },
    sealRecipeForMailbox: () => {
      if (opts.mismatch) throw new Error('hash');
      return new Uint8Array([9, 9]);
    },
    fetchImpl: (async (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET';
      calls.push({ url, method });
      if (opts.offline) throw new TypeError('Failed to fetch');
      return method === 'POST'
        ? new Response('{}', { status: opts.post ?? 201 })
        : new Response(new Uint8Array([1]), { status: opts.key ?? 200 });
    }) as unknown as typeof fetch,
  });
  return { backend, calls, built, openVault };
}

describe('sending a recipe to a family mailbox', () => {
  it('seals the recipe and never puts the invitation key in a request', async () => {
    const { backend, calls, built, openVault } = setup();
    await expect(backend.sendToMailbox('abuela', 'SECRETO', FIELDS, ' Lola ')).resolves.toEqual({
      title: 'Gazpacho',
    });
    expect(calls).toEqual([
      { url: '/v1/mailbox/abuela/pubkey', method: 'GET' },
      { url: '/v1/mailbox/abuela/items', method: 'POST' },
    ]);
    expect(JSON.parse(built[0] ?? '{}').note).toBe('Receta de Lola.\nMuy frío.');
    expect(openVault).not.toHaveBeenCalled();
  });

  it('leaves the note as written when there is no name', async () => {
    const { backend, built } = setup();
    await backend.sendToMailbox('abuela', 'k', FIELDS, '  ');
    expect(JSON.parse(built[0] ?? '{}').note).toBe('Muy frío.');
  });

  it('sends nothing when the server key is not the one in the invitation', async () => {
    const { backend, calls } = setup({ mismatch: true });
    await expect(backend.sendToMailbox('abuela', 'k', FIELDS, '')).rejects.toThrow(/no coincide/);
    expect(calls.some((c) => c.method === 'POST')).toBe(false);
  });

  it('explains a full mailbox, a missing one, a cut invitation and no connection', async () => {
    await expect(setup({ post: 507 }).backend.sendToMailbox('a', 'k', FIELDS, '')).rejects.toThrow(
      /lleno/,
    );
    await expect(setup({ key: 404 }).backend.checkMailboxInvite('a', 'k')).rejects.toThrow(
      /ya no funciona/,
    );
    await expect(setup().backend.checkMailboxInvite('a', '')).rejects.toThrow(/le falta una parte/);
    await expect(setup({ offline: true }).backend.checkMailboxInvite('a', 'k')).rejects.toThrow(
      /No hay conexión/,
    );
  });
});
