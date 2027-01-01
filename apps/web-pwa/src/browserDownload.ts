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

/** Inicia la descarga de un array de bytes en el navegador. */
export function downloadBytes(filename: string, bytes: Uint8Array, mimeType: string): void {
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

/** Inicia la descarga en el navegador a partir de datos codificados en base64. */
export function downloadBase64File(filename: string, bytesB64: string, mimeType: string): void {
  downloadBytes(filename, decodeBase64ToBytes(bytesB64), mimeType);
}
