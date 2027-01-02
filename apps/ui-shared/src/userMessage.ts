// Convierte un error de un backend en una frase clara en castellano para la persona usuaria.
//
// La app nativa serializa `TauriBoundaryError` como `{ kind, detail? }` (y `state_poisoned` sin
// `detail`), mientras que el backend web suele lanzar `Error` con texto en castellano llano. Cualquier
// error técnico, traza cruda o cadena en inglés se sustituye por una frase segura en castellano y
// nunca por `[object Object]`.

const GENERIC_FALLBACK = 'No se pudo completar la operación. Inténtalo de nuevo.';

const TAURI_KIND_FALLBACKS = {
  domain: 'Los datos de la receta no son válidos. Revísalos e inténtalo de nuevo.',
  db: 'No se pudieron leer o guardar tus recetas en el dispositivo.',
  nutrition: 'No se pudo calcular la información nutricional de la receta.',
  capture: 'No se pudo leer o estructurar la receta.',
  native_image_ocr_unavailable_on_desktop:
    'La lectura de fotos con cámara solo está disponible en iPhone y Android. En este dispositivo puedes pegar el texto o traer la receta de una página web.',
  book_engine: 'No se pudo preparar el libro de recetas.',
  crypto_or_backup: 'No se pudo completar la operación de seguridad o copia.',
  backup_passphrase_required: 'Esta copia tiene contraseña. Escríbela para poder restaurarla.',
  backup_wrong_passphrase: 'La contraseña de la copia no es correcta. Inténtalo de nuevo.',
  backup_not_encrypted:
    'Esta copia no tiene contraseña. Si la tuya la tenía, este archivo no es tu copia. Para restaurarla de todos modos, borra la contraseña y vuelve a intentarlo.',
  backup_corrupted: 'Ese archivo de copia de seguridad está dañado o no es válido.',
  state_poisoned: 'La aplicación tuvo un problema interno. Ciérrala y vuelve a abrirla.',
  sharing: 'No se pudo enviar ni recibir la receta.',
} as const;

type TauriBoundaryKind = keyof typeof TAURI_KIND_FALLBACKS;

const SPECIFIC_USER_FACING_KINDS: ReadonlySet<TauriBoundaryKind> = new Set<TauriBoundaryKind>([
  'native_image_ocr_unavailable_on_desktop',
  'backup_passphrase_required',
  'backup_wrong_passphrase',
  'backup_not_encrypted',
  'backup_corrupted',
]);

function isTauriBoundaryKind(value: unknown): value is TauriBoundaryKind {
  return typeof value === 'string' && Object.prototype.hasOwnProperty.call(TAURI_KIND_FALLBACKS, value);
}

function isUsableUserText(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed.length === 0) return false;
  if (trimmed.startsWith('{') || trimmed.startsWith('[')) return false;
  if (trimmed.includes('[object Object]')) return false;
  if (/\n\s*at\s+/.test(trimmed)) return false;
  if (/^(TypeError|SyntaxError|ReferenceError|RangeError|URIError|DOMException|Error):/.test(trimmed)) {
    return false;
  }
  return true;
}

function extractMessageFromObject(obj: Record<string, unknown>, fallback: string): string | null {
  if (isTauriBoundaryKind(obj.kind)) {
    if (obj.kind === 'sharing' && typeof obj.detail === 'object' && obj.detail !== null) {
      const detail = obj.detail as { message?: unknown };
      if (typeof detail.message === 'string' && isUsableUserText(detail.message)) {
        return detail.message.trim();
      }
    }
    if (SPECIFIC_USER_FACING_KINDS.has(obj.kind)) {
      return TAURI_KIND_FALLBACKS[obj.kind];
    }
    return fallback.trim() || TAURI_KIND_FALLBACKS[obj.kind];
  }

  if (typeof obj.kind === 'string' && typeof obj.detail === 'object' && obj.detail !== null) {
    const detail = obj.detail as { message?: unknown };
    if (typeof detail.message === 'string' && isUsableUserText(detail.message)) {
      return detail.message.trim();
    }
    return null;
  }

  if (typeof obj.message === 'string') {
    const name = typeof obj.name === 'string' ? obj.name : 'Error';
    if (name !== 'Error') return null;
    const trimmed = obj.message.trim();
    if (trimmed.startsWith('{')) {
      return parseJsonUserMessage(trimmed, fallback);
    }
    if (isUsableUserText(trimmed)) {
      return trimmed;
    }
  }

  return null;
}

function parseJsonUserMessage(raw: string, fallback: string): string | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed === 'object' && parsed !== null) {
      return extractMessageFromObject(parsed as Record<string, unknown>, fallback);
    }
  } catch {
    // No es JSON válido: se usará `fallback`.
  }
  return null;
}

export function userMessage(err: unknown, fallback: string): string {
  const trimmedFallback = fallback.trim();
  const safeFallback = trimmedFallback || GENERIC_FALLBACK;

  if (typeof err === 'string') {
    const trimmed = err.trim();
    if (trimmed.startsWith('{')) {
      return parseJsonUserMessage(trimmed, trimmedFallback) ?? safeFallback;
    }
    return safeFallback;
  }

  // Los errores del navegador (`TypeError`, `DOMException`…) vienen en inglés y son técnicos.
  if (err instanceof Error) {
    if (err.name === 'Error') {
      const text = err.message.trim();
      if (text.startsWith('{')) {
        return parseJsonUserMessage(text, trimmedFallback) ?? safeFallback;
      }
      if (isUsableUserText(text)) {
        return text;
      }
    }
    return safeFallback;
  }

  if (typeof err === 'object' && err !== null) {
    return extractMessageFromObject(err as Record<string, unknown>, trimmedFallback) ?? safeFallback;
  }

  return safeFallback;
}
