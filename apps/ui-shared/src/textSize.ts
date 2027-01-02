// Tamaño de letra elegido en Ajustes. Se guarda en el dispositivo.

const KEY = 'cocinametu.letra';

export function readLargeText(): boolean {
  try {
    return localStorage.getItem(KEY) === 'grande';
  } catch {
    return false;
  }
}

export function applyLargeText(large: boolean): void {
  if (large) document.documentElement.dataset['letra'] = 'grande';
  else delete document.documentElement.dataset['letra'];
  try {
    localStorage.setItem(KEY, large ? 'grande' : 'normal');
  } catch {
    // Sin almacenamiento, la letra grande dura hasta cerrar.
  }
}

/** Cuerpo de letra de iOS, en px, con el ajuste de fábrica. */
const IOS_BODY_PX = 17;
/**
 * El texto llega como mucho al doble. Los ajustes de accesibilidad de iOS pasan del triple, y con
 * eso no cabe una palabra por línea en un teléfono. No se baja de 1: la letra base ya es de 18px.
 */
const MAX_SYSTEM_FACTOR = 2;

function applySystemTextSize(): void {
  const probe = document.createElement('span');
  probe.style.font = '-apple-system-body';
  probe.style.position = 'absolute';
  probe.style.visibility = 'hidden';
  document.body.append(probe);
  const size = Number.parseFloat(getComputedStyle(probe).fontSize);
  probe.remove();
  if (!Number.isFinite(size)) return;
  const factor = Math.min(MAX_SYSTEM_FACTOR, Math.max(1, size / IOS_BODY_PX));
  document.documentElement.style.setProperty('--letra-sistema', String(factor));
}

/**
 * En iPhone y iPad la página no recibe el tamaño de letra de los ajustes del sistema: hay que
 * medirlo. Se repite al volver a la aplicación, porque se cambia fuera de ella.
 */
export function watchSystemTextSize(): void {
  // Solo iOS admite esta propiedad. En Mac la fuente del sistema mide 13px y no sirve de medida.
  if (!CSS.supports('-webkit-touch-callout', 'none')) return;
  applySystemTextSize();
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') applySystemTextSize();
  });
}
