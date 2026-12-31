// Dónde se descarga la aplicación. Al publicarla en una tienda basta con poner aquí su dirección:
// la portada enseña el botón de esa tienda y deja de ofrecer el archivo directo.

export const APP_STORE_URL: string | null = null;
export const GOOGLE_PLAY_URL: string | null = null;
export const ANDROID_FILE_URL = '/descargas/cocinametu.apk';

export type VisitorDevice = 'android' | 'iphone' | 'computer';

export function visitorDevice(): VisitorDevice {
  const agent = navigator.userAgent;
  if (/Android/.test(agent)) return 'android';
  const touchMac = agent.includes('Macintosh') && navigator.maxTouchPoints > 1;
  return /iPhone|iPad/.test(agent) || touchMac ? 'iphone' : 'computer';
}
