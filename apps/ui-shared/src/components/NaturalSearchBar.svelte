<script lang="ts">
  import type { SearchDetectedFilters } from '../types.js';

  interface Props {
    query: string;
    detectedFilters: SearchDetectedFilters | null;
    elapsedMs?: number | null;
    onSearchChange: (nextQuery: string) => void;
  }

  let {
    query,
    detectedFilters,
    elapsedMs = null,
    onSearchChange,
  }: Props = $props();

  const categoryLabels: Record<string, string> = {
    starter: 'Entrantes',
    soup: 'De cuchara',
    main: 'Principales',
    dessert: 'Postres',
    sauce: 'Salsas',
    drink: 'Bebidas',
  };

  let activeBadges = $derived.by(() => {
    const out: string[] = [];
    if (!detectedFilters) return out;
    if (detectedFilters.max_minutes !== null) {
      out.push(`<= ${detectedFilters.max_minutes} min`);
    }
    if (detectedFilters.category) {
      out.push(categoryLabels[detectedFilters.category] ?? detectedFilters.category);
    }
    if (detectedFilters.min_spicy !== null && detectedFilters.min_spicy > 0) {
      out.push('Toque picante');
    }
    for (const flag of detectedFilters.dietary_flags) {
      if (flag === 'gluten_free') out.push('Sin gluten');
      else if (flag === 'lactose_free') out.push('Sin lactosa');
      else if (flag === 'vegan') out.push('Vegano');
      else if (flag === 'vegetarian') out.push('Vegetariano');
      else out.push(flag);
    }
    return out;
  });
</script>

<div class="search-wrap">
  <label for="natural-recipe-search" class="visually-hidden">
    Buscar recetas en lenguaje natural
  </label>
  <div class="search-pill">
    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true" class="search-icon">
      <circle cx="11" cy="11" r="7" stroke="currentColor" stroke-width="2.2" />
      <path d="M16.5 16.5L21 21" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
    </svg>
    <input
      id="natural-recipe-search"
      type="search"
      value={query}
      placeholder="Buscar por sabor, tiempo, ingrediente... (ej. cuchara en < 25 min)"
      oninput={(e) => onSearchChange((e.currentTarget as HTMLInputElement).value)}
    />
    {#if query.trim().length > 0}
      <button
        type="button"
        class="clear-btn"
        aria-label="Limpiar búsqueda"
        onclick={() => onSearchChange('')}
      >
        ✕
      </button>
    {/if}
  </div>

  {#if activeBadges.length > 0 || elapsedMs !== null}
    <div class="detected-row" aria-live="polite">
      {#each activeBadges as badge}
        <span class="badge-pill badge-mint">{badge}</span>
      {/each}
      {#if elapsedMs !== null && query.trim().length > 0}
        <span class="speed-note">RRF local · {elapsedMs.toFixed(1)} ms</span>
      {/if}
    </div>
  {/if}
</div>

<style>
  .search-wrap {
    display: flex;
    flex-direction: column;
    gap: 0.55rem;
  }

  .search-pill {
    display: flex;
    align-items: center;
    gap: 0.65rem;
    min-block-size: 52px;
    background: var(--bg-card);
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    padding-inline: 1.1rem 0.65rem;
    box-shadow: var(--shadow-bento);
  }

  .search-pill:focus-within {
    border-color: var(--color-tangerine);
  }

  .search-icon {
    color: var(--text-secondary);
    flex: none;
  }

  input {
    flex: 1;
    min-inline-size: 0;
    border: 0;
    background: transparent;
    color: var(--text-primary);
    font-size: 0.98rem;
    outline: none;
  }

  .clear-btn {
    border: 0;
    background: var(--bg-canvas);
    color: var(--text-secondary);
    border-radius: var(--radius-pill);
    inline-size: 38px;
    block-size: 38px;
    min-inline-size: 38px;
    min-block-size: 38px;
    cursor: pointer;
    font-weight: 700;
  }

  .detected-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.45rem;
    padding-inline: 0.35rem;
  }

  .speed-note {
    font-family: var(--font-mono);
    font-size: 0.76rem;
    color: var(--text-secondary);
  }
</style>
