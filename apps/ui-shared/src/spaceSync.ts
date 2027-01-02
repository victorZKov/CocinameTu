/** Hace un cambio en un buzón y pone la pantalla al día. Devuelve si ha salido bien. */
export type SpaceRun = (
  /** Frase para cuando falla y el error no trae otra mejor. */
  fallback: string,
  action: () => Promise<unknown>,
  /** Confirmación. */
  done?: string,
) => Promise<boolean>;

/** Resultado de la última vez que se miró si había algo nuevo. */
export type SpaceSyncState = 'ok' | 'offline' | 'failed';

/**
 * Pide las novedades de los buzones sin que se monten dos peticiones. Lo que se pide mientras hay
 * otra en marcha se da por atendido, salvo después de un cambio: entonces se repite una vez al acabar.
 */
export function createSpaceSync(
  sync: () => Promise<{ offline: boolean }>,
  done: (state: SpaceSyncState) => Promise<void>,
): (afterChange?: boolean) => void {
  let running = false;
  let again = false;

  async function run(): Promise<void> {
    running = true;
    do {
      again = false;
      let state: SpaceSyncState;
      try {
        state = (await sync()).offline ? 'offline' : 'ok';
      } catch {
        state = 'failed';
      }
      // Lo que falle al volver a leer se arregla en la siguiente ocasión.
      await done(state).catch(() => undefined);
    } while (again);
    running = false;
  }

  return (afterChange = false) => {
    if (!running) void run();
    else if (afterChange) again = true;
  };
}
