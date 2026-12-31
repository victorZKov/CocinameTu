// Reduce una foto de portada antes de compartirla.
//
// Es una operación de dibujo del navegador (canvas): no contiene lógica de recetas. Rust vuelve a
// comprobar el formato y el tamaño al construir el envío (`cover_bytes_from_data_url`).

/** Tamaño máximo de una portada compartida, en bytes. El mismo límite se valida en Rust. */
const MAX_COVER_BYTES = 220 * 1024;

/** Intentos de mayor a menor calidad hasta que la foto quepa en `MAX_COVER_BYTES`. */
const ATTEMPTS: ReadonlyArray<{ maxSidePx: number; quality: number }> = [
  { maxSidePx: 1000, quality: 0.75 },
  { maxSidePx: 1000, quality: 0.6 },
  { maxSidePx: 800, quality: 0.6 },
  { maxSidePx: 640, quality: 0.55 },
  { maxSidePx: 480, quality: 0.5 },
];

function decodedByteLength(dataUrl: string): number {
  const base64Length = dataUrl.length - dataUrl.indexOf(',') - 1;
  return Math.floor((base64Length * 3) / 4);
}

function loadImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error('No se pudo leer la foto'));
    image.src = src;
  });
}

/**
 * Devuelve la foto reducida como data URL (WebP si el motor web sabe codificarlo; si no, JPEG),
 * o `null` si no se pudo preparar. Con `null`, la receta se comparte sin foto.
 */
export async function prepareCoverForSharing(dataUrl: string): Promise<string | null> {
  if (typeof document === 'undefined') return null;

  let image: HTMLImageElement;
  try {
    image = await loadImage(dataUrl);
  } catch {
    return null;
  }
  const longestSide = Math.max(image.naturalWidth, image.naturalHeight);
  if (longestSide === 0) return null;

  for (const attempt of ATTEMPTS) {
    const scale = Math.min(1, attempt.maxSidePx / longestSide);
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
    const context = canvas.getContext('2d');
    if (!context) return null;
    // Fondo blanco: JPEG no tiene transparencia.
    context.fillStyle = '#ffffff';
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(image, 0, 0, canvas.width, canvas.height);

    let reduced = canvas.toDataURL('image/webp', attempt.quality);
    if (!reduced.startsWith('data:image/webp')) {
      // WebKit no codifica WebP desde canvas y devuelve PNG: se usa JPEG.
      reduced = canvas.toDataURL('image/jpeg', attempt.quality);
    }
    if (!reduced.startsWith('data:image/webp') && !reduced.startsWith('data:image/jpeg')) {
      return null;
    }
    if (decodedByteLength(reduced) <= MAX_COVER_BYTES) {
      return reduced;
    }
  }
  return null;
}
