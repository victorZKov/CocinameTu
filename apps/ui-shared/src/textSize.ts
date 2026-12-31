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
