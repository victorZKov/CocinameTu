import type { UnlockWay } from './types.js';

/** «con …»: tu cara, tu huella… */
export const unlockWith: Record<UnlockWay, string> = {
  face: 'tu cara',
  finger: 'tu huella',
  finger_or_face: 'tu huella o tu cara',
  code: 'el código de tu móvil',
};
