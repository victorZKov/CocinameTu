<script lang="ts">
  import { untrack } from 'svelte';
  import { focusContent } from '../screenFocus.js';

  interface Props {
    /** Confirmación: desaparece sola. */
    message: string | null;
    /** Error: se queda hasta que la persona lo cierra. */
    error: string | null;
    onCloseError: () => void;
    /** Pantalla actual: al cambiar, se recupera el sitio reservado para la confirmación. */
    screen: unknown;
  }

  let { message, error, onCloseError, screen }: Props = $props();

  /** Dónde estaba el foco antes de entrar en el aviso, para devolverlo al cerrarlo. */
  let previous: Element | null = null;

  function remember(event: FocusEvent): void {
    previous = event.relatedTarget as Element | null;
  }

  function close(event: MouseEvent): void {
    const dialog = (event.currentTarget as Element).closest('dialog');
    onCloseError();
    if (previous instanceof HTMLElement && previous.isConnected && previous !== document.body) {
      previous.focus();
      return;
    }
    const heading = (dialog ?? document).querySelector<HTMLElement>(dialog ? 'h1, h2' : 'main h1');
    if (heading) focusContent(heading);
  }

  /** Alto reservado encima de la pantalla, en px. */
  let space = $state(0);

  /**
   * La confirmación está fija arriba. Si taparía «Volver» o el título de la pantalla, la página le deja ese
   * sitio y lo conserva hasta la pantalla siguiente: quitarlo antes movería los botones mientras
   * alguien va a pulsarlos.
   */
  function reserveSpace(notice: HTMLElement) {
    const observer = new ResizeObserver(() => {
      const own = notice.getBoundingClientRect();
      const covered = [...document.querySelectorAll('main h1, main .back')].some((element) => {
        const box = element.getBoundingClientRect();
        return box.height > 0 && box.top < own.bottom && box.bottom > own.top;
      });
      if (covered) space = own.height;
    });
    observer.observe(notice);
    return () => observer.disconnect();
  }

  $effect(() => {
    void screen;
    untrack(() => {
      if (!message) space = 0;
    });
  });

  $effect(() => {
    if (space === 0) return;
    const root = document.documentElement.style;
    root.setProperty('--notice-space', `calc(${space}px + 1rem)`);
    return () => root.removeProperty('--notice-space');
  });

  /**
   * Una ventana modal deja inerte y tapado todo lo que queda fuera de ella, así que mientras hay una
   * abierta los avisos se pintan dentro. La pantalla de bloqueo sigue por encima de todo.
   */
  function followDialog(area: HTMLElement) {
    const home = area.parentElement as HTMLElement;
    /** Ventanas modales abiertas, en el orden en que se han abierto. */
    let dialogs: HTMLDialogElement[] = [];

    function place(): void {
      dialogs = dialogs.filter((dialog) => dialog.isConnected && dialog.matches(':modal'));
      const locked = dialogs.some((dialog) => dialog.classList.contains('lock'));
      const target = (locked ? undefined : dialogs.at(-1)) ?? home;
      if (area.parentElement !== target) target.append(area);
    }

    const observer = new MutationObserver((changes) => {
      for (const { type, target } of changes) {
        if (type === 'attributes' && target instanceof HTMLDialogElement) {
          dialogs = dialogs.filter((dialog) => dialog !== target);
          if (target.open) dialogs.push(target);
        }
      }
      place();
    });
    observer.observe(document.body, { subtree: true, childList: true, attributeFilter: ['open'] });

    // Las ventanas se cierran al tocar fuera de ellas, y el aviso queda fuera de su recuadro.
    const keep = (event: Event): void => event.stopPropagation();
    area.addEventListener('pointerdown', keep);
    area.addEventListener('pointerup', keep);

    return () => {
      observer.disconnect();
      home.append(area);
    };
  }
</script>

<div>
  <div class="toast-area" {@attach followDialog}>
    <!-- Las dos regiones están siempre, para que los lectores anuncien el texto cuando llega. -->
    <div role="status">
      {#if message}<p class="notice" {@attach reserveSpace}>{message}</p>{/if}
    </div>
    <div class={{ notice: error }} onfocusin={remember}>
      <div role="alert">
        {#if error}<p>{error}</p>{/if}
      </div>
      {#if error}
        <button type="button" class="btn-pill btn-neutral" onclick={close}>Cerrar</button>
      {/if}
    </div>
  </div>
</div>

<style>
  :global(html) {
    scroll-padding-block-start: var(--notice-space, 0px);
  }

  :global(body) {
    padding-block-start: var(--notice-space, 0px);
  }

  .toast-area {
    position: fixed;
    z-index: 30;
    inset-inline: 1rem;
    inset-block-start: calc(0.75rem + env(safe-area-inset-top, 0px));
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.5rem;
    pointer-events: none;
  }

  .notice {
    box-sizing: border-box;
    max-inline-size: min(100%, 34rem);
    max-block-size: 70dvh;
    overflow-y: auto;
    padding: 0.9rem 1.3rem;
    /* El borde solo se ve con los colores forzados del sistema, donde no hay fondo. */
    border: 2px solid transparent;
    border-radius: var(--radius-md);
    background: var(--text-primary);
    color: #fff;
    font-weight: 700;
    box-shadow: 0 8px 24px rgba(30, 25, 22, 0.3);
    pointer-events: auto;
  }

  div.notice {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    align-items: center;
    gap: 0.6rem 1rem;
  }
</style>
