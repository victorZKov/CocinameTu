<script lang="ts">
  import type { AppTab } from '../types.js';
  import Icon, { type IconName } from './Icon.svelte';

  interface Props {
    active: AppTab;
    showBook: boolean;
    onSelect: (tab: AppTab) => void;
  }

  let { active, showBook, onSelect }: Props = $props();

  const all: Array<{ id: AppTab; label: string; icon: IconName }> = [
    { id: 'home', label: 'Inicio', icon: 'home' },
    { id: 'recipes', label: 'Recetas', icon: 'recipes' },
    { id: 'book', label: 'Libro', icon: 'book' },
    { id: 'settings', label: 'Ajustes', icon: 'settings' },
  ];
  let tabs = $derived(all.filter((tab) => tab.id !== 'book' || showBook));

  let bar: HTMLElement;

  // El alto cambia con el tamaño de la letra y con el número de filas: se mide para dejar ese
  // hueco bajo el contenido.
  $effect(() => {
    const root = document.documentElement.style;
    const observer = new ResizeObserver(() => {
      root.setProperty('--alto-menu', `${bar.offsetHeight}px`);
    });
    observer.observe(bar, { box: 'border-box' });
    return () => {
      observer.disconnect();
      root.removeProperty('--alto-menu');
    };
  });
</script>

<nav aria-label="Principal" bind:this={bar}>
  <strong class="brand">CocinameTu</strong>
  {#each tabs as tab (tab.id)}
    <button
      type="button"
      aria-current={active === tab.id ? 'page' : undefined}
      onclick={() => onSelect(tab.id)}
    >
      <Icon name={tab.icon} />
      <span>{tab.label}</span>
    </button>
  {/each}
</nav>

<style>
  nav {
    position: fixed;
    z-index: 20;
    inset-inline: min(0.75rem, 17px);
    inset-block-end: calc(0.6rem + env(safe-area-inset-bottom, 0px));
    display: flex;
    /* Cuando los nombres no caben, pasan a dos filas en vez de montarse. */
    flex-wrap: wrap;
    gap: 0.25rem;
    padding: min(0.35rem, 8px);
    border: 1px solid var(--border-subtle);
    border-radius: min(2rem, 44px);
    background: var(--bg-elevated);
    box-shadow: 0 8px 28px rgba(30, 25, 22, 0.16);
  }

  .brand {
    display: none;
  }

  button {
    position: relative;
    flex: 1 1 0;
    min-inline-size: max-content;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.1rem;
    min-block-size: min(3.5rem, 78px);
    padding: min(0.3rem, 7px);
    border: 0;
    border-radius: 1.6rem;
    background: none;
    color: var(--text-secondary);
    /* El tope es el doble de la letra normal. */
    font-size: min(0.86rem, 32px);
    font-weight: 700;
    cursor: pointer;
  }

  button[aria-current='page'] {
    background: var(--color-tangerine-soft);
    color: var(--color-action);
  }

  /* Una raya además del color, para distinguir la sección sin ver colores. Es un borde y no un
     fondo para que se conserve con colores forzados. */
  button[aria-current='page']::after {
    content: '';
    position: absolute;
    inset-block-end: 0.15rem;
    inset-inline: 30%;
    border-block-start: 4px solid var(--color-action);
    border-radius: 4px;
  }

  @media (forced-colors: active) {
    button[aria-current='page']::after {
      border-color: HighlightText;
    }
  }

  @media (min-width: 768px) {
    nav {
      position: sticky;
      inset-block: 0 auto;
      inset-inline: auto;
      block-size: 100dvh;
      flex-direction: column;
      flex-wrap: nowrap;
      overflow-y: auto;
      border: 0;
      border-inline-end: 1px solid var(--border-subtle);
      border-radius: 0;
      box-shadow: none;
      padding: 1.75rem 1rem;
    }

    .brand {
      display: block;
      font-family: var(--font-display);
      font-size: 1.4rem;
      padding: 0 0.9rem 1.25rem;
    }

    button {
      flex: none;
      flex-direction: row;
      justify-content: flex-start;
      gap: 0.8rem;
      padding-inline: 0.9rem;
      font-size: 1rem;
    }

    button[aria-current='page']::after {
      inset-block: 20%;
      inset-inline: 0.15rem auto;
      border-block-start: 0;
      border-inline-start: 4px solid var(--color-action);
    }
  }

  @media (min-width: 768px) and (forced-colors: active) {
    button[aria-current='page']::after {
      border-color: HighlightText;
    }
  }
</style>
