<script lang="ts">
  import NaturalSearchBar from '../components/NaturalSearchBar.svelte';
  import OcrHeroCard from '../components/OcrHeroCard.svelte';
  import RecipeBentoCard from '../components/RecipeBentoCard.svelte';
  import type { RecipeCardItem, SearchDetectedFilters } from '../types.js';

  interface Props {
    cookbookName?: string;
    recipes: RecipeCardItem[];
    searchQuery: string;
    activeQuickChip: string | null;
    detectedFilters: SearchDetectedFilters | null;
    searchElapsedMs: number | null;
    showHero?: boolean;
    onSearchChange: (q: string) => void;
    onSelectQuickChip: (chipQuery: string | null) => void;
    onOpenRecipe: (item: RecipeCardItem) => void;
    onCaptureMode: (mode: 'ocr' | 'url' | 'manual') => void;
    /** Abre el diálogo para importar recetas recibidas. Sin esta prop no se muestra el botón. */
    onImportRecipes?: () => void;
  }

  let {
    cookbookName = 'Recetario Familiar',
    recipes,
    searchQuery,
    activeQuickChip,
    detectedFilters,
    searchElapsedMs,
    showHero = true,
    onSearchChange,
    onSelectQuickChip,
    onOpenRecipe,
    onCaptureMode,
    onImportRecipes,
  }: Props = $props();

  const quickChips: Array<{ id: string; label: string; query: string }> = [
    { id: 'soup', label: '🥄 De cuchara', query: 'plato de cuchara sopa guiso' },
    { id: 'fast', label: '⚡ < 20 min', query: 'rapido en menos de 20 minutos' },
    { id: 'dessert', label: '🍰 Postres de casa', query: 'postres dulces caseros' },
    { id: 'spicy', label: '🌶️ Toque picante', query: 'con toque picante' },
    { id: 'gf', label: '🌾 Sin gluten', query: 'sin gluten' },
  ];

  let quickToday = $derived(
    [...recipes].sort((a, b) => a.total_minutes - b.total_minutes)[0] ?? null,
  );
  let withFamilyTrick = $derived(
    recipes.find((r) => Boolean(r.doc.author_note && r.doc.author_note.trim().length > 0)) ??
      recipes[0] ??
      null,
  );
</script>

<div class="home-stack">
  <header class="family-header">
    <div>
      <h1>¡Hola, Familia!</h1>
      <p class="subtitle">Vuestras recetas y manuscritos, guardados para siempre en casa.</p>
    </div>
    <div class="header-pills">
      <span class="badge-pill badge-saffron">{cookbookName}</span>
      <span class="badge-pill badge-mint">🔒 100 % en tu dispositivo</span>
      {#if onImportRecipes}
        <button type="button" class="btn-pill btn-neutral import-btn" onclick={onImportRecipes}>
          Importar recetas
        </button>
      {/if}
    </div>
  </header>

  <NaturalSearchBar
    query={searchQuery}
    {detectedFilters}
    elapsedMs={searchElapsedMs}
    {onSearchChange}
  />

  {#if showHero && searchQuery.trim().length === 0}
    <OcrHeroCard onAction={onCaptureMode} />

    {#if quickToday || withFamilyTrick}
      <section class="bento-grid-2 featured-pair" aria-label="Destacados de hoy">
        {#if quickToday}
          <button
            type="button"
            class="bento-card bento-mint featured-tile"
            onclick={() => onOpenRecipe(quickToday)}
          >
            <span class="tile-kicker mint-kicker">Rápida para hoy</span>
            <strong>{quickToday.doc.title}</strong>
            <span class="tile-meta">{quickToday.total_minutes} min · {quickToday.doc.servings_base} comensales</span>
          </button>
        {/if}

        {#if withFamilyTrick}
          <button
            type="button"
            class="bento-card bento-berry featured-tile"
            onclick={() => onOpenRecipe(withFamilyTrick)}
          >
            <span class="tile-kicker berry-kicker">Con truco familiar</span>
            <strong>{withFamilyTrick.doc.title}</strong>
            <span class="tile-meta">
              {withFamilyTrick.doc.author_note ?? 'Secreto de cocina familiar'}
            </span>
          </button>
        {/if}
      </section>
    {/if}
  {/if}

  <div class="chip-rail" role="region" aria-label="Filtros rápidos">
    {#each quickChips as chip (chip.id)}
      <button
        type="button"
        class="quick-chip"
        aria-pressed={activeQuickChip === chip.query}
        onclick={() => onSelectQuickChip(activeQuickChip === chip.query ? null : chip.query)}
      >
        {chip.label}
      </button>
    {/each}
  </div>

  <section aria-labelledby="recipes-grid-heading" class="grid-section">
    <div class="section-head">
      <h2 id="recipes-grid-heading">
        {searchQuery.trim().length > 0 ? 'Resultados en tu recetario' : 'Recetas de la familia'}
      </h2>
      <span class="count-pill">{recipes.length} platos</span>
    </div>

    {#if recipes.length === 0}
      <div class="bento-card empty-state">
        <h3>No hay platos que coincidan con ese filtro</h3>
        <p>Prueba otra búsqueda en lenguaje natural o captura una nueva receta familiar.</p>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine"
          onclick={() => onSelectQuickChip(null)}
        >
          Ver todo el recetario
        </button>
      </div>
    {:else}
      <div class="bento-recipes-grid">
        {#each recipes as item (item.doc.id)}
          <RecipeBentoCard {item} onOpen={onOpenRecipe} />
        {/each}
      </div>
    {/if}
  </section>
</div>

<style>
  .home-stack {
    display: flex;
    flex-direction: column;
    gap: 1.2rem;
  }

  .family-header {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: flex-start;
    gap: 0.75rem;
  }

  h1 {
    font-size: clamp(1.6rem, 3vw, 2.1rem);
  }

  .subtitle {
    color: var(--text-secondary);
    font-size: 0.94rem;
    margin-block-start: 0.2rem;
  }

  .header-pills {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.45rem;
  }

  .import-btn {
    min-block-size: var(--target-min);
  }

  .featured-tile {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.35rem;
    text-align: left;
    cursor: pointer;
  }

  .featured-tile strong {
    font-family: var(--font-display);
    font-size: 1.08rem;
    color: var(--text-primary);
  }

  .tile-kicker {
    font-size: 0.76rem;
    font-weight: 800;
    border-radius: var(--radius-pill);
    padding: 0.18rem 0.6rem;
    background: rgba(255, 255, 255, 0.75);
  }

  .mint-kicker {
    color: var(--color-mint-ink);
  }

  .berry-kicker {
    color: var(--color-berry-ink);
  }

  .tile-meta {
    font-size: 0.82rem;
    color: var(--text-secondary);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  @media (max-width: 560px) {
    .featured-pair {
      grid-template-columns: 1fr;
    }
  }

  .chip-rail {
    display: flex;
    gap: 0.55rem;
    overflow-x: auto;
    padding-block: 0.2rem;
    scrollbar-width: thin;
  }

  .quick-chip {
    flex: none;
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--bg-card);
    color: var(--text-primary);
    padding: 0.55rem 1rem;
    font-weight: 700;
    font-size: 0.88rem;
    cursor: pointer;
    transition: transform 140ms ease;
  }

  .quick-chip[aria-pressed='true'] {
    background: var(--color-tangerine);
    border-color: var(--color-tangerine);
    color: var(--text-on-accent);
  }

  .grid-section {
    display: flex;
    flex-direction: column;
    gap: 0.85rem;
  }

  .section-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }

  .section-head h2 {
    font-size: 1.25rem;
  }

  .count-pill {
    font-family: var(--font-mono);
    font-size: 0.82rem;
    color: var(--text-secondary);
  }

  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.65rem;
  }
</style>
