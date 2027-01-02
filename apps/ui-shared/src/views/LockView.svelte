<script lang="ts">
  import { onMount } from 'svelte';
  import { focusContent } from '../screenFocus.js';
  import { readSenderName } from '../senderName.js';
  import type { UnlockWay } from '../types.js';
  import { unlockWith } from '../unlockWay.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    way: UnlockWay | null;
    onUnlock: () => Promise<void>;
  }

  let { way, onUnlock }: Props = $props();

  const name = readSenderName();
  let busy = $state(false);
  let error = $state('');

  async function open(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await onUnlock();
    } catch (err) {
      error = userMessage(err, 'No te hemos reconocido. Prueba otra vez.');
    } finally {
      busy = false;
    }
  }

  // La pantalla de cierre es un `<dialog>` modal: así queda por encima de las demás ventanas, que
  // siguen abiertas debajo y no se pueden leer ni usar hasta identificarse.
  let dialogEl: HTMLDialogElement;
  let buttonEl: HTMLButtonElement;
  /** Dónde estaba la persona, para devolverle allí el foco al abrir. */
  let previous = document.activeElement;

  /** Abre el cierre por encima de todo. Si ya estaba abierto, lo vuelve a poner el primero. */
  function raise(): void {
    if (!dialogEl.isConnected) return;
    if (dialogEl.open) dialogEl.close();
    // Si otra ventana se ha abierto después, al identificarse el foco vuelve a esa ventana.
    const active = document.activeElement;
    if (active && active !== document.body && !dialogEl.contains(active)) previous = active;
    dialogEl.showModal();
    buttonEl.focus();
  }

  onMount(() => {
    raise();
    // Otra ventana abierta con la aplicación ya cerrada quedaría encima del cierre.
    const observer = new MutationObserver((changes) => {
      const another = changes.some(
        ({ target }) => target !== dialogEl && target instanceof HTMLDialogElement && target.open,
      );
      if (another) raise();
    });
    observer.observe(document.body, { subtree: true, attributeFilter: ['open'] });
    // Se pide nada más abrir. Si se cancela, queda el botón.
    void open();

    return () => {
      observer.disconnect();
      // Se espera a que la pantalla de debajo deje de estar `inert`.
      queueMicrotask(() => {
        if (previous instanceof HTMLElement && previous !== document.body && previous.isConnected) {
          previous.focus();
        } else {
          focusTitle();
        }
      });
    };
  });

  /**
   * Si antes del cierre no había nada enfocado, el foco va al título de la pantalla. Al abrir por
   * primera vez el título aún no está pintado: se espera a que salga.
   */
  function focusTitle(): void {
    const observer = new MutationObserver(attempt);
    function attempt(): void {
      // Si se ha vuelto a cerrar o la persona ya está en otra cosa, no se toca el foco.
      const taken = document.activeElement && document.activeElement !== document.body;
      const heading = document.querySelector<HTMLElement>('main h1');
      if (!taken && !document.querySelector('dialog.lock')) {
        if (!heading) return;
        // Sin contorno: el navegador lo pinta aunque nadie use el teclado, y el título no se pulsa.
        heading.style.outline = 'none';
        heading.addEventListener('blur', () => heading.style.removeProperty('outline'), {
          once: true,
        });
        // Sin desplazar, para que quien estaba a media receta no vuelva arriba.
        focusContent(heading, { preventScroll: true });
      }
      observer.disconnect();
    }
    observer.observe(document.body, { subtree: true, childList: true });
    attempt();
  }

  /** Escape no cierra el cierre. */
  function keepOpen(event: Event): void {
    if (!(event instanceof KeyboardEvent) || event.key === 'Escape') event.preventDefault();
  }
</script>

<svelte:window onkeydown={keepOpen} />

<dialog
  bind:this={dialogEl}
  class="lock"
  aria-labelledby="lock-title"
  oncancel={keepOpen}
  onclose={() => {
    // El navegador puede cerrarlo aunque se anule `cancel`.
    if (!dialogEl.open) raise();
  }}
>
  <p class="logo">CocinameTu</p>
  <h1 id="lock-title">Hola{name ? `, ${name}` : ''}</h1>
  <!-- `aria-disabled` y no `disabled`: un botón desactivado pierde el foco. -->
  <button
    bind:this={buttonEl}
    type="button"
    class="btn-pill btn-primary-tangerine main-action"
    aria-disabled={busy}
    onclick={() => void open()}
  >
    {way ? `Abrir con ${unlockWith[way]}` : 'Abrir mis recetas'}
  </button>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
</dialog>

<style>
  .lock {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 1.4rem;
    /* Se quitan el tamaño, el borde y el margen que el navegador pone a un `<dialog>`. */
    box-sizing: border-box;
    inline-size: 100%;
    block-size: 100%;
    max-inline-size: none;
    max-block-size: none;
    margin: 0;
    border: 0;
    padding: 1.5rem max(1.5rem, calc((100vw - 28rem) / 2));
    background: var(--bg-canvas);
    color: inherit;
    text-align: center;
  }

  .lock::backdrop {
    background: var(--bg-canvas);
  }

  button[aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  h1 {
    font-size: 2.1rem;
  }

  .logo {
    font-family: var(--font-display);
    font-size: 1.4rem;
    font-weight: 800;
    color: var(--color-action);
  }
</style>
