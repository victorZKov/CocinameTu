<script lang="ts">
  import type { AppTab } from '../types.js';

  interface Props {
    activeTab: AppTab;
    cookbookName?: string;
    onSelectTab: (tab: AppTab) => void;
    onOpenCapture: () => void;
  }

  let {
    activeTab,
    cookbookName = 'Recetario de Casa',
    onSelectTab,
    onOpenCapture,
  }: Props = $props();
</script>

<nav class="nav-shell" aria-label="Principal">
  <div class="sidebar-brand">
    <span class="brand-dot" aria-hidden="true"></span>
    <div>
      <strong class="brand-title">CocinameTu</strong>
      <span class="brand-sub">{cookbookName}</span>
    </div>
  </div>

  <div class="nav-items">
    <button
      type="button"
      class="nav-btn"
      aria-current={activeTab === 'home' ? 'page' : undefined}
      onclick={() => onSelectTab('home')}
    >
      <svg width="22" height="22" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M4 10.5L12 4l8 6.5V20a1 1 0 0 1-1 1h-4.5v-5.5h-5V21H5a1 1 0 0 1-1-1v-9.5Z"
          stroke="currentColor"
          stroke-width="2.1"
          stroke-linejoin="round"
        />
      </svg>
      <span>Inicio</span>
    </button>

    <button
      type="button"
      class="nav-btn"
      aria-current={activeTab === 'recipes' ? 'page' : undefined}
      onclick={() => onSelectTab('recipes')}
    >
      <svg width="22" height="22" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M4 6.5A2.5 2.5 0 0 1 6.5 4H12v16H6.5A2.5 2.5 0 0 0 4 22V6.5Zm16 0A2.5 2.5 0 0 0 17.5 4H12v16h5.5A2.5 2.5 0 0 1 20 22V6.5Z"
          stroke="currentColor"
          stroke-width="2.1"
          stroke-linejoin="round"
        />
      </svg>
      <span>Recetas</span>
    </button>

    <button
      type="button"
      class="fab-scanner"
      aria-label="Escanear o añadir nueva receta"
      onclick={onOpenCapture}
    >
      <svg width="26" height="26" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2"
          stroke="currentColor"
          stroke-width="2.2"
          stroke-linecap="round"
        />
        <circle cx="12" cy="12" r="3.5" stroke="currentColor" stroke-width="2.2" />
      </svg>
      <span class="fab-label">Capturar</span>
    </button>

    <button
      type="button"
      class="nav-btn"
      aria-current={activeTab === 'books' ? 'page' : undefined}
      onclick={() => onSelectTab('books')}
    >
      <svg width="22" height="22" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M6 4h11a2 2 0 0 1 2 2v14H7a2 2 0 0 1-2-2V5a1 1 0 0 1 1-1Zm0 13h13"
          stroke="currentColor"
          stroke-width="2.1"
          stroke-linecap="round"
        />
      </svg>
      <span>Libros</span>
    </button>

    <button
      type="button"
      class="nav-btn"
      aria-current={activeTab === 'settings' ? 'page' : undefined}
      onclick={() => onSelectTab('settings')}
    >
      <svg width="22" height="22" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M12 3l7 3v5c0 5-3.2 8.7-7 10-3.8-1.3-7-5-7-10V6l7-3Z"
          stroke="currentColor"
          stroke-width="2.1"
          stroke-linejoin="round"
        />
      </svg>
      <span>Ajustes</span>
    </button>
  </div>
</nav>

<style>
  .nav-shell {
    position: fixed;
    inset-inline: 0;
    inset-block-end: 0;
    z-index: 30;
    background: var(--bg-elevated);
    border-block-start: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-nav);
    padding-block-start: 0.35rem;
    padding-block-end: max(0.5rem, env(safe-area-inset-bottom, 0px));
    padding-inline: max(0.5rem, env(safe-area-inset-left, 0px))
      max(0.5rem, env(safe-area-inset-right, 0px));
  }

  .sidebar-brand {
    display: none;
  }

  .nav-items {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    align-items: end;
    max-inline-size: 560px;
    margin-inline: auto;
  }

  .nav-btn {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.2rem;
    background: transparent;
    border: 0;
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    font-size: 0.76rem;
    font-weight: 700;
    padding: 0.4rem 0.25rem;
    cursor: pointer;
    transition: transform 140ms ease, opacity 140ms ease;
  }

  .nav-btn[aria-current='page'] {
    color: var(--text-primary);
    background: var(--color-tangerine-soft);
  }

  .fab-scanner {
    justify-self: center;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    inline-size: 60px;
    block-size: 60px;
    margin-block-start: -22px;
    border-radius: var(--radius-pill);
    border: 3px solid var(--bg-elevated);
    background: var(--color-tangerine);
    color: var(--text-on-accent);
    box-shadow: var(--shadow-cta);
    cursor: pointer;
    transition: transform 140ms ease;
  }

  .fab-scanner:active {
    transform: scale(0.95);
  }

  .fab-label {
    position: absolute;
    clip-path: inset(50%);
    width: 1px;
    height: 1px;
    overflow: hidden;
  }

  @media (min-width: 768px) {
    .nav-shell {
      position: sticky;
      inset-block-start: 0;
      block-size: 100dvh;
      border-block-start: 0;
      border-inline-end: 1px solid var(--border-subtle);
      box-shadow: none;
      padding: 1.5rem 1rem;
      display: flex;
      flex-direction: column;
      gap: 1.5rem;
    }

    .sidebar-brand {
      display: flex;
      align-items: center;
      gap: 0.75rem;
      padding-inline: 0.5rem;
    }

    .brand-dot {
      inline-size: 14px;
      block-size: 14px;
      border-radius: var(--radius-pill);
      background: var(--color-tangerine);
      box-shadow: 0 0 0 5px var(--color-tangerine-soft);
    }

    .brand-title {
      display: block;
      font-family: var(--font-display);
      font-size: 1.2rem;
    }

    .brand-sub {
      display: block;
      font-size: 0.78rem;
      color: var(--text-secondary);
    }

    .nav-items {
      display: flex;
      flex-direction: column;
      align-items: stretch;
      gap: 0.45rem;
      margin: 0;
    }

    .nav-btn {
      flex-direction: row;
      justify-content: flex-start;
      gap: 0.75rem;
      font-size: 0.95rem;
      padding: 0.75rem 0.95rem;
      border-radius: var(--radius-md);
    }

    .fab-scanner {
      order: -1;
      inline-size: 100%;
      block-size: 54px;
      margin-block-start: 0;
      margin-block-end: 0.65rem;
      gap: 0.6rem;
      border: 0;
    }

    .fab-label {
      position: static;
      clip-path: none;
      width: auto;
      height: auto;
      font-weight: 800;
      font-size: 0.95rem;
    }
  }
</style>
