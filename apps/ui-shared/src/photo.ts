// Preparación de fotos en el dispositivo: girarlas, reducirlas y pasarlas a lo que pide el motor.

const DEFAULT_PHOTO_MAX_SIDE = 1600;
export const MAX_PHOTO_BYTES = 512 * 1024;
const JPEG_QUALITIES = [0.88, 0.76, 0.64, 0.52, 0.4] as const;

const UNREADABLE = 'No se ha podido abrir la foto. Prueba con otra o haz una nueva.';
const TOO_LARGE = 'La foto ocupa demasiado incluso después de reducirla. Prueba con otra.';

function decodedByteLength(dataUrl: string): number {
  const comma = dataUrl.indexOf(',');
  if (comma < 0) return Number.POSITIVE_INFINITY;
  const base64 = dataUrl.slice(comma + 1).replace(/=+$/, '');
  return Math.floor((base64.length * 3) / 4);
}

function dimensionsOf(decoded: ImageBitmap | HTMLImageElement): { width: number; height: number } {
  if ('naturalWidth' in decoded) {
    return {
      width: decoded.naturalWidth || decoded.width,
      height: decoded.naturalHeight || decoded.height,
    };
  }
  return { width: decoded.width, height: decoded.height };
}

/**
 * Abre la foto ya girada. Primero lee el archivo entero: las fotos que entrega la galería de Android no
 * siempre se pueden decodificar directamente. Si `createImageBitmap` no puede, se prueba con `<img>`.
 */
async function decode(file: File): Promise<ImageBitmap | HTMLImageElement> {
  if (file.type && !file.type.startsWith('image/')) {
    throw new Error(UNREADABLE);
  }
  const bytes = await file.arrayBuffer();
  if (bytes.byteLength === 0) throw new Error(UNREADABLE);
  const blob = new Blob([bytes], { type: file.type || 'image/jpeg' });
  try {
    return await createImageBitmap(blob, { imageOrientation: 'from-image' });
  } catch {
    if (typeof URL === 'undefined' || typeof Image === 'undefined') {
      throw new Error(UNREADABLE);
    }
    const url = URL.createObjectURL(blob);
    try {
      const image = new Image();
      image.src = url;
      await image.decode();
      return image;
    } catch {
      throw new Error(UNREADABLE);
    } finally {
      URL.revokeObjectURL(url);
    }
  }
}

async function drawUpright(file: File, maxSide: number): Promise<HTMLCanvasElement> {
  const bitmap = await decode(file);
  const { width, height } = dimensionsOf(bitmap);
  if (width <= 0 || height <= 0 || !Number.isFinite(width) || !Number.isFinite(height)) {
    if ('close' in bitmap) bitmap.close();
    throw new Error(UNREADABLE);
  }
  const ratio = Math.min(1, maxSide / Math.max(width, height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(width * ratio));
  canvas.height = Math.max(1, Math.round(height * ratio));
  const context = canvas.getContext('2d');
  if (!context) {
    if ('close' in bitmap) bitmap.close();
    throw new Error(UNREADABLE);
  }
  if (typeof context.fillRect === 'function') {
    context.fillStyle = '#ffffff';
    context.fillRect(0, 0, canvas.width, canvas.height);
  }
  context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  if ('close' in bitmap) bitmap.close();
  return canvas;
}

/** Foto derecha y reducida, como data URL JPEG con tope de tamaño en bytes. */
export async function photoToJpeg(
  file: File,
  maxSide = DEFAULT_PHOTO_MAX_SIDE,
  maxBytes = MAX_PHOTO_BYTES,
): Promise<string> {
  if (typeof document === 'undefined') {
    throw new Error(UNREADABLE);
  }
  const targetMaxSide =
    Number.isFinite(maxSide) && maxSide > 0 ? Math.round(maxSide) : DEFAULT_PHOTO_MAX_SIDE;
  const canvas = await drawUpright(file, targetMaxSide);

  for (const quality of JPEG_QUALITIES) {
    const dataUrl = canvas.toDataURL('image/jpeg', quality);
    if (!dataUrl.startsWith('data:image/jpeg;base64,')) {
      throw new Error(UNREADABLE);
    }
    if (decodedByteLength(dataUrl) <= maxBytes) {
      return dataUrl;
    }
  }
  throw new Error(TOO_LARGE);
}

/** Píxeles en gris de la foto, para buscar en ella un código QR. */
export async function photoToLuma(
  file: File,
): Promise<{ width: number; height: number; lumaB64: string }> {
  const canvas = await drawUpright(file, 1400);
  const { width, height } = canvas;
  const rgba = canvas.getContext('2d')?.getImageData(0, 0, width, height).data;
  if (!rgba) throw new Error('No se ha podido leer la foto. Prueba otra vez.');
  let binary = '';
  for (let i = 0; i < rgba.length; i += 4) {
    const gray = ((rgba[i] ?? 0) * 77 + (rgba[i + 1] ?? 0) * 150 + (rgba[i + 2] ?? 0) * 29) >> 8;
    binary += String.fromCharCode(gray);
  }
  return { width, height, lumaB64: btoa(binary) };
}
