// Nombre de quien usa la aplicación. Se pone al enviar recetas y para saludar. No sale del dispositivo
// salvo dentro de las recetas que la persona envía.

const KEY = 'cocinametu.share.sender-name';

export function readSenderName(): string {
  try {
    return localStorage.getItem(KEY) ?? '';
  } catch {
    return '';
  }
}

export function saveSenderName(name: string): void {
  try {
    localStorage.setItem(KEY, name.trim());
  } catch {
    // Sin almacenamiento, el nombre dura hasta cerrar.
  }
}
