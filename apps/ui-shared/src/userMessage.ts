// Convierte un error de un backend en una frase para el usuario.
//
// Los backends escriben el mensaje en castellano llano cuando el fallo es algo que el usuario puede
// entender o resolver: la app nativa lo envía como `{ kind: 'sharing', detail: { message } }` y el
// backend web como un `Error` normal. Para cualquier otro error se muestra `fallback`.

interface SharingBoundaryError {
  kind: 'sharing';
  detail: { message: string };
}

function isSharingBoundaryError(err: unknown): err is SharingBoundaryError {
  if (typeof err !== 'object' || err === null) return false;
  const candidate = err as { kind?: unknown; detail?: { message?: unknown } };
  return candidate.kind === 'sharing' && typeof candidate.detail?.message === 'string';
}

export function userMessage(err: unknown, fallback: string): string {
  if (isSharingBoundaryError(err)) {
    return err.detail.message;
  }
  // Los errores del navegador (`TypeError`, `DOMException`…) vienen en inglés y son técnicos.
  if (err instanceof Error && err.name === 'Error') {
    const text = err.message.trim();
    // Un mensaje que empieza por "{" es un error técnico serializado, no una frase para el usuario.
    if (text.length > 0 && !text.startsWith('{')) {
      return text;
    }
  }
  return fallback;
}
