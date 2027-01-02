import type { WebPersistenceMode } from './deviceVault.js';

export interface EphemeralSessionSnapshot {
  persistenceMode: WebPersistenceMode;
  recipeCount: number;
}

export interface BeforeUnloadTarget {
  addEventListener(type: 'beforeunload', listener: (event: BeforeUnloadEvent) => void): void;
  removeEventListener(type: 'beforeunload', listener: (event: BeforeUnloadEvent) => void): void;
}

/**
 * Solo se debe confirmar antes de cerrar o recargar cuando la sesión es efímera en RAM y hay
 * recetas del usuario en memoria que se perderían.
 */
export function shouldWarnBeforeUnload(state: EphemeralSessionSnapshot): boolean {
  return state.persistenceMode === 'ephemeral_ram' && state.recipeCount > 0;
}

export function handleEphemeralBeforeUnload(
  event: Pick<BeforeUnloadEvent, 'preventDefault' | 'returnValue'>,
): string {
  event.preventDefault();
  event.returnValue = '';
  return '';
}

export function syncBeforeUnloadWarning(
  target: BeforeUnloadTarget,
  state: EphemeralSessionSnapshot,
  isRegistered: boolean,
): boolean {
  const shouldRegister = shouldWarnBeforeUnload(state);
  if (shouldRegister && !isRegistered) {
    target.addEventListener('beforeunload', handleEphemeralBeforeUnload);
    return true;
  }
  if (!shouldRegister && isRegistered) {
    target.removeEventListener('beforeunload', handleEphemeralBeforeUnload);
    return false;
  }
  return isRegistered;
}

export function getEphemeralBannerCopy(recipeCount: number): string {
  if (recipeCount > 0) {
    const label = recipeCount === 1 ? '1 receta' : `${recipeCount} recetas`;
    const lost = recipeCount === 1 ? 'Se borrará' : 'Se borrarán';
    return `Tienes ${label} sin guardar. ${lost} si cierras o recargas esta página.`;
  }
  return 'Las recetas que añadas no se guardan. Se borrarán si cierras o recargas esta página.';
}
