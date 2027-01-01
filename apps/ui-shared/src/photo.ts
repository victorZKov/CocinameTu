// Preparación de fotos en el dispositivo: girarlas, reducirlas y pasarlas a lo que pide el motor.

const UNREADABLE = 'No se ha podido abrir la foto. Prueba con otra o haz una nueva.';

/**
 * Abre la foto ya girada. Primero lee el archivo entero: las fotos que entrega la galería de Android no
 * siempre se pueden decodificar directamente. Si `createImageBitmap` no puede, se prueba con `<img>`.
 */
async function decode(file: File): Promise<ImageBitmap | HTMLImageElement> {
  const bytes = await file.arrayBuffer();
  if (bytes.byteLength === 0) throw new Error(UNREADABLE);
  const blob = new Blob([bytes], { type: file.type || 'image/jpeg' });
  try {
    return await createImageBitmap(blob, { imageOrientation: 'from-image' });
  } catch {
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
  const ratio = Math.min(1, maxSide / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(bitmap.width * ratio));
  canvas.height = Math.max(1, Math.round(bitmap.height * ratio));
  canvas.getContext('2d')?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  if ('close' in bitmap) bitmap.close();
  return canvas;
}

/** Foto derecha y reducida, como data URL JPEG. */
export async function photoToJpeg(file: File, maxSide: number): Promise<string> {
  return (await drawUpright(file, maxSide)).toDataURL('image/jpeg', 0.88);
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
