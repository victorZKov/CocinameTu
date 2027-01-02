/** Pone el foco en un título o en una zona que no es un control. */
export function focusContent(element: HTMLElement, options?: FocusOptions): void {
  if (!element.hasAttribute('tabindex')) element.tabIndex = -1;
  element.focus(options);
}

/**
 * Lleva el foco al título de la pantalla nueva, para que quien usa lector de pantalla o teclado sepa
 * que ha cambiado y empiece a leerla desde arriba.
 */
export function createScreenFocus(): {
  /** Se llama antes de cambiar de pantalla. */
  screenChanges(): void;
  /** Vigila las pantallas que se pintan dentro de `container`. Devuelve cómo dejar de hacerlo. */
  watch(container: HTMLElement): () => void;
} {
  let container: HTMLElement | null = null;
  /** Hay un cambio de pantalla sin atender. `before` es lo que tenía el foco al pedirlo. */
  let change: { before: Element | null } | null = null;
  let heading: HTMLElement | null = null;
  /** Lo último que la persona ha usado. Si desaparece, la pantalla se ha sustituido. */
  let used: Element | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function settle(): void {
    // Con la aplicación cerrada no se toca el foco.
    if (!container || container.inert) return;
    const current = container.querySelector<HTMLElement>('main h1');
    const replaced = current !== heading;
    heading = current;
    // Algunas pantallas pintan el título después de cargar: se espera a que aparezca.
    if (!current) return;
    const active = document.activeElement;
    const lost = !active || active === document.body;
    // Si la pantalla nueva ya ha puesto el foco en algo suyo, se respeta.
    const wanted = change
      ? lost || active === change.before
      : replaced && lost && used !== null && !used.isConnected;
    change = null;
    if (!wanted) return;
    used = null;
    focusContent(current);
  }

  // Se espera a que la pantalla esté pintada y a que ella misma haya puesto su foco, si quiere.
  function schedule(): void {
    clearTimeout(timer);
    timer = setTimeout(settle, 0);
  }

  return {
    screenChanges() {
      change = { before: document.activeElement };
      schedule();
    },
    watch(element) {
      container = element;
      heading = element.querySelector<HTMLElement>('main h1');
      const remember = (event: Event): void => {
        used = event.target as Element;
      };
      element.addEventListener('focusin', remember);
      element.addEventListener('click', remember, true);
      const observer = new MutationObserver(schedule);
      observer.observe(element, { subtree: true, childList: true });
      return () => {
        observer.disconnect();
        element.removeEventListener('focusin', remember);
        element.removeEventListener('click', remember, true);
        clearTimeout(timer);
        container = null;
      };
    },
  };
}
