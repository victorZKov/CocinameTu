<script lang="ts">
  import { visitorDevice } from '../appLinks.js';

  interface Props {
    onGo: (path: string) => void;
    /** Abre el código para ver aquí las recetas del móvil. Solo en la portada. */
    onPhoneCode?: () => void;
  }

  let { onGo, onPhoneCode }: Props = $props();
  let menu: HTMLElement | undefined = $state();
  let opener: HTMLButtonElement | undefined = $state();

  // En un móvil la opción no sirve: las recetas ya están ahí. En un ordenador se enseña aunque
  // la ventana sea estrecha, porque al ampliar la página cuenta como estrecha.
  const handheld = visitorDevice() !== 'computer';

  function pick(action: () => void): void {
    menu?.hidePopover();
    action();
  }

  // Al salir con el tabulador el menú taparía lo que tiene el foco. Sin destino no se cierra:
  // en Safari un toque en una opción no le da el foco y se perdería la pulsación.
  function closeOnLeave(event: FocusEvent): void {
    const next = event.relatedTarget;
    if (!(next instanceof Node) || next === opener || menu?.contains(next)) return;
    menu?.hidePopover();
  }

  // Con la letra grande la cabecera ocupa dos líneas y el menú taparía su botón: se baja hasta
  // debajo de él, sin pasar de media pantalla para que queden opciones a la vista.
  function placeBelowOpener(): void {
    if (!menu || !opener) return;
    const below = Math.min(opener.getBoundingClientRect().bottom + 8, window.innerHeight / 2);
    menu.style.setProperty('--menu-top', `max(4.6rem, ${below}px)`);
  }

  function follow(event: MouseEvent, path: string): void {
    event.preventDefault();
    pick(() => onGo(path));
  }
</script>

<header>
  <a class="logo" href="/" onclick={(event) => follow(event, '/')}>CocinameTu</a>
  <button
    type="button"
    class="btn-pill btn-neutral"
    popovertarget="site-menu"
    bind:this={opener}
    onfocusout={closeOnLeave}
  >
    Menú
  </button>
  <nav
    id="site-menu"
    popover
    bind:this={menu}
    aria-label="Menú"
    onbeforetoggle={placeBelowOpener}
    onfocusout={closeOnLeave}
  >
    <a href="/" onclick={(event) => follow(event, '/')}>Instalar la aplicación</a>
    <a href="/app" onclick={(event) => follow(event, '/app')}>
      Versión web, con menos opciones
    </a>
    {#if onPhoneCode}
      <button type="button" class={{ 'wide-only': handheld }} onclick={() => pick(onPhoneCode)}>
        Ver las recetas de mi móvil
      </button>
    {/if}
    <a class="small" href="/tecnico" onclick={(event) => follow(event, '/tecnico')}>
      Información técnica
    </a>
  </nav>
</header>

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    padding-block: 0.9rem;
  }

  .logo {
    font-family: var(--font-display);
    /* El tope en `vw` solo actúa con la letra ampliada en pantallas estrechas: el nombre tiene
       que caber entero. */
    font-size: min(1.5rem, 11vw);
    font-weight: 800;
    color: var(--color-action);
    text-decoration: none;
  }

  header > button {
    flex: none;
    margin-inline-start: auto;
  }

  nav {
    position: fixed;
    inset: var(--menu-top, 4.6rem) max(1rem, calc((100vw - 1080px) / 2)) auto auto;
    inline-size: min(20rem, calc(100vw - 2rem));
    max-block-size: calc(100dvh - var(--menu-top, 4.6rem) - 1rem);
    overflow-y: auto;
    margin: 0;
    padding: 0.4rem;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    box-shadow: 0 16px 40px rgba(30, 25, 22, 0.2);
  }

  nav :is(a, button) {
    display: flex;
    align-items: center;
    inline-size: 100%;
    min-block-size: 3.4rem;
    padding: 0.5rem clamp(8px, 100vw - 15rem, 1rem);
    overflow-wrap: anywhere;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--text-primary);
    font-weight: 700;
    text-align: start;
    text-decoration: none;
    cursor: pointer;
  }

  nav :is(a, button):hover {
    background: var(--color-tangerine-soft);
  }

  nav .small {
    margin-block-start: 0.3rem;
    border-block-start: 1px solid var(--border-subtle);
    border-radius: 0;
    font-weight: 500;
    color: var(--text-secondary);
  }

  @media (max-width: 767px) {
    nav .wide-only {
      display: none;
    }
  }
</style>
