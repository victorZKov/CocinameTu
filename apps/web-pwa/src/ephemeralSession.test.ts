import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import EphemeralBanner from './components/EphemeralBanner.svelte';
import {
  getEphemeralBannerCopy,
  handleEphemeralBeforeUnload,
  shouldWarnBeforeUnload,
  syncBeforeUnloadWarning,
  type BeforeUnloadTarget,
} from './ephemeralSession.js';

describe('ephemeral_ram beforeunload protection', () => {
  it('warns on beforeunload only when persistenceMode is ephemeral_ram and recipes exist in RAM', () => {
    expect(shouldWarnBeforeUnload({ persistenceMode: 'ephemeral_ram', recipeCount: 0 })).toBe(
      false,
    );
    expect(shouldWarnBeforeUnload({ persistenceMode: 'ephemeral_ram', recipeCount: 1 })).toBe(true);
    expect(shouldWarnBeforeUnload({ persistenceMode: 'remember_encrypted', recipeCount: 0 })).toBe(
      false,
    );
    expect(shouldWarnBeforeUnload({ persistenceMode: 'remember_encrypted', recipeCount: 5 })).toBe(
      false,
    );
  });

  it('registers and unregisters the beforeunload listener across state transitions', () => {
    const addEventListener = vi.fn();
    const removeEventListener = vi.fn();
    const target: BeforeUnloadTarget = { addEventListener, removeEventListener };

    let registered = false;
    // Ephemeral without recipes: do not register.
    registered = syncBeforeUnloadWarning(
      target,
      { persistenceMode: 'ephemeral_ram', recipeCount: 0 },
      registered,
    );
    expect(registered).toBe(false);
    expect(addEventListener).not.toHaveBeenCalled();

    // Ephemeral with recipes: register once.
    registered = syncBeforeUnloadWarning(
      target,
      { persistenceMode: 'ephemeral_ram', recipeCount: 2 },
      registered,
    );
    expect(registered).toBe(true);
    expect(addEventListener).toHaveBeenCalledTimes(1);
    expect(addEventListener).toHaveBeenCalledWith('beforeunload', handleEphemeralBeforeUnload);

    // Staying ephemeral with more recipes does not double-register.
    registered = syncBeforeUnloadWarning(
      target,
      { persistenceMode: 'ephemeral_ram', recipeCount: 3 },
      registered,
    );
    expect(registered).toBe(true);
    expect(addEventListener).toHaveBeenCalledTimes(1);

    // Switching to remember_encrypted unregisters beforeunload.
    registered = syncBeforeUnloadWarning(
      target,
      { persistenceMode: 'remember_encrypted', recipeCount: 3 },
      registered,
    );
    expect(registered).toBe(false);
    expect(removeEventListener).toHaveBeenCalledTimes(1);
    expect(removeEventListener).toHaveBeenCalledWith('beforeunload', handleEphemeralBeforeUnload);
  });

  it('cancels beforeunload event and clears returnValue when triggered', () => {
    const preventDefault = vi.fn();
    const event = { preventDefault, returnValue: 'initial' as unknown as boolean };
    handleEphemeralBeforeUnload(event);
    expect(preventDefault).toHaveBeenCalledTimes(1);
    expect(event.returnValue).toBe('');
  });
});

describe('ephemeral mode banner', () => {
  it('renders a visible unsaved warning with quick actions to remember or export', () => {
    expect(getEphemeralBannerCopy(0)).toContain('no se guardan');
    expect(getEphemeralBannerCopy(1)).toContain('1 receta sin guardar. Se borrará si');
    expect(getEphemeralBannerCopy(2)).toContain('2 recetas sin guardar. Se borrarán si');
    for (const count of [0, 1, 2]) {
      expect(getEphemeralBannerCopy(count)).not.toMatch(/efímera|RAM|memoria/);
    }

    const { body } = render(EphemeralBanner, {
      props: {
        recipeCount: 2,
        busy: false,
        error: '',
        onEnableRemember: () => undefined,
        onExport: () => undefined,
      },
    });
    expect(body).toContain('Recetas sin guardar');
    expect(body).toContain('Se borrarán si cierras o recargas esta página');
    expect(body).toContain('Guardar en este equipo');
    expect(body).toContain('Exportar copia (.cocina)');
  });
});
