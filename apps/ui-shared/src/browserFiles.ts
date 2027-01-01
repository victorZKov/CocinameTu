// Utilidades de archivos del navegador que usan varias pantallas: pasar base64 a bytes, descargar un
// archivo generado y leer un archivo elegido por el usuario.

import type { RecetarioBackend } from './types.js';

/** Decodifica base64 estándar o base64url, con o sin relleno. */
export function decodeBase64ToBytes(b64: string): Uint8Array {
  const normalized = b64.replace(/-/g, '+').replace(/_/g, '/');
  const padded = normalized + '='.repeat((4 - (normalized.length % 4)) % 4);
  const bin = atob(padded);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

/** Ofrece `bytes` al usuario como descarga con el nombre indicado. */
export function triggerBrowserDownload(filename: string, bytes: Uint8Array, mimeType: string): void {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  const blob = new Blob([copy.buffer], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

export interface DeliverFileResult {
  saved: boolean;
  savedPath: string | null;
}

/**
 * Entrega un archivo generado: en escritorio nativo lo escribe en disco y devuelve la ruta;
 * en móvil abre el menú nativo para guardarlo o enviarlo; en navegador lo descarga como `blob:`.
 */
export async function deliverFile(
  backend: Pick<RecetarioBackend, 'shareFile' | 'saveExportedFile'>,
  filename: string,
  bytesB64: string,
  mimeType: string,
): Promise<DeliverFileResult> {
  if (backend.saveExportedFile) {
    const savedPath = await backend.saveExportedFile(filename, mimeType, bytesB64);
    return { saved: savedPath !== null, savedPath };
  }
  if (backend.shareFile) {
    await backend.shareFile(filename, mimeType, bytesB64);
    return { saved: true, savedPath: null };
  }
  triggerBrowserDownload(filename, decodeBase64ToBytes(bytesB64), mimeType);
  return { saved: true, savedPath: null };
}

/** Lee un archivo elegido por el usuario y devuelve su contenido en base64 estándar. */
export function readFileAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error('No se pudo leer el archivo'));
    reader.onload = () => {
      const result = typeof reader.result === 'string' ? reader.result : '';
      // `readAsDataURL` devuelve "data:<tipo>;base64,<contenido>".
      resolve(result.slice(result.indexOf(',') + 1));
    };
    reader.readAsDataURL(file);
  });
}
