<script lang="ts">
  import {
    ActiveCookingView,
    CategoryIllustration,
    ImportBundleModal,
    NutritionRingsCard,
    ServingsStepper,
    type NutritionPerServingView,
    type RecipeCardItem,
    type ScaledRecipe,
  } from '@recetario/ui-shared';
  import type { SharedPackCards, WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    shareId: string;
    fragmentHash: string;
    onGoHome: () => void;
    onSavedToPrivateApp: () => void;
  }

  let {
    backend,
    shareId,
    fragmentHash,
    onGoHome,
    onSavedToPrivateApp,
  }: Props = $props();

  let loading = $state(true);
  let errorMessage = $state<string | null>(null);
  let pack = $state<SharedPackCards | null>(null);
  let selectedIndex = $state(0);
  let scaled = $state<ScaledRecipe | null>(null);
  let nutrition = $state<NutritionPerServingView | null>(null);
  let cookingMode = $state(false);
  let importOpen = $state(false);
  let savedSomething = $state(false);

  let recipeCard = $derived<RecipeCardItem | null>(pack?.recipes[selectedIndex] ?? null);
  let recipeCount = $derived(pack?.recipes.length ?? 0);
  /** La cabecera del envío solo aparece si hay varias recetas o se sabe quién las envía. */
  let showPackHeader = $derived(recipeCount > 1 || Boolean(pack?.shared_by));
  /** Enlace completo de esta página: es lo que abre la ventana de guardar. */
  let pageLink = $derived(
    typeof window !== 'undefined' ? window.location.href : `/s/${shareId}${fragmentHash}`,
  );

  /** Número de la última petición de `showRecipe`; descarta respuestas de una receta anterior. */
  let showRecipeRequest = 0;

  /** Carga cantidades y nutrición de la receta elegida dentro del envío. */
  async function showRecipe(index: number, current: SharedPackCards): Promise<void> {
    const card = current.recipes[index];
    if (!card) return;
    showRecipeRequest += 1;
    const request = showRecipeRequest;
    selectedIndex = index;
    scaled = null;
    nutrition = null;
    const [sc, nut] = await Promise.all([
      backend.scaleRecipe(card.doc, card.doc.servings_base),
      backend.analyzeNutrition(card.doc),
    ]);
    // No se compara `pack` con `current`: `pack` es un proxy de estado y nunca es el mismo objeto.
    if (request !== showRecipeRequest) return;
    scaled = sc;
    nutrition = nut;
  }

  async function loadSharedPack(): Promise<void> {
    loading = true;
    errorMessage = null;
    pack = null;
    try {
      const cleanKey = fragmentHash.replace(/^#/, '').trim();
      if (!cleanKey) {
        throw new Error('A este enlace le falta una parte. Pide que te lo envíen otra vez completo.');
      }
      const opened = await backend.decryptPublicShareRoute(shareId, cleanKey);
      pack = opened;
      await showRecipe(0, opened);
    } catch (err) {
      errorMessage =
        err instanceof Error && !err.message.trim().startsWith('{')
          ? err.message
          : 'No se ha podido abrir. Comprueba que el enlace esté completo.';
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void shareId;
    void fragmentHash;
    void loadSharedPack();
  });

  async function handleServingsChange(nextServings: number): Promise<void> {
    if (!recipeCard) return;
    scaled = await backend.scaleRecipe(recipeCard.doc, nextServings);
  }

  function closeImport(): void {
    importOpen = false;
    if (savedSomething) {
      onSavedToPrivateApp();
    }
  }
</script>

{#if cookingMode && recipeCard}
  <ActiveCookingView
    recipe={recipeCard.doc}
    onSetWakeLock={(enabled) => backend.setCookingWakeLock(enabled)}
    onExit={() => {
      cookingMode = false;
    }}
  />
{:else}
  <div class="share-page">
    <header class="share-topbar">
      <button type="button" class="btn-pill btn-neutral" onclick={onGoHome}>← Inicio</button>
      <span class="badge-pill badge-mint">Privado: solo se puede leer con este enlace</span>
    </header>

    {#if loading}
      <section class="bento-card state-card" aria-live="polite">
        <h1>Abriendo…</h1>
        <p>Un momento, estamos preparando lo que te han enviado.</p>
      </section>
    {:else if errorMessage}
      <section class="bento-card bento-berry state-card" role="alert">
        <h1>No se ha podido abrir el enlace</h1>
        <p>{errorMessage}</p>
        <div class="actions-row">
          <button type="button" class="btn-pill btn-primary-tangerine" onclick={onGoHome}>
            Ir al inicio
          </button>
        </div>
      </section>
    {:else if pack && recipeCard}
      {#if showPackHeader}
        <section class="bento-card pack-header" aria-labelledby="pack-title">
          <div class="pack-heading">
            <h1 id="pack-title">
              {#if recipeCount > 1}
                {pack.bundle_title ?? `${recipeCount} recetas`}
              {:else}
                Te han enviado una receta
              {/if}
            </h1>
            <div class="meta-pills">
              {#if pack.shared_by}
                <span class="badge-pill badge-berry">De: {pack.shared_by}</span>
              {/if}
              {#if recipeCount > 1}
                <span class="badge-pill badge-saffron">{recipeCount} recetas</span>
              {/if}
            </div>
          </div>

          {#if recipeCount > 1}
            <ul class="pack-list" aria-label="Recetas de este envío">
              {#each pack.recipes as entry, index (entry.doc.id)}
                <li>
                  <button
                    type="button"
                    class="pack-item {index === selectedIndex ? 'is-selected' : ''}"
                    aria-pressed={index === selectedIndex}
                    onclick={() => {
                      if (pack) void showRecipe(index, pack);
                    }}
                  >
                    <span class="pack-thumb bento-saffron">
                      {#if entry.cover_data_url}
                        <img src={entry.cover_data_url} alt="" />
                      {:else}
                        <CategoryIllustration category={entry.doc.category} size={32} />
                      {/if}
                    </span>
                    <span class="pack-item-text">
                      <strong>{entry.doc.title}</strong>
                      <span>{entry.total_minutes} min · {entry.doc.servings_base} raciones</span>
                    </span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/if}

      <main class="share-grid" id="shared-recipe-main">
        <article class="bento-card recipe-main-card">
          <div class="hero-header">
            <div class="visual-thumb bento-saffron">
              {#if recipeCard.cover_data_url}
                <img src={recipeCard.cover_data_url} alt={recipeCard.doc.title} />
              {:else}
                <CategoryIllustration category={recipeCard.doc.category} size={64} />
              {/if}
            </div>
            <div class="title-col">
              <div class="meta-pills">
                <span class="badge-pill badge-tangerine">{recipeCard.total_minutes} min</span>
                <span class="badge-pill badge-saffron">
                  {recipeCard.doc.servings_base} raciones
                </span>
              </div>
              <svelte:element this={showPackHeader ? 'h2' : 'h1'} class="recipe-title">
                {recipeCard.doc.title}
              </svelte:element>
              {#if recipeCard.doc.author_note}
                <blockquote class="family-note">
                  «{recipeCard.doc.author_note}»
                </blockquote>
              {/if}
            </div>
          </div>

          <div class="toolbar-row">
            <ServingsStepper
              servings={scaled?.target_servings ?? recipeCard.doc.servings_base}
              baseServings={recipeCard.doc.servings_base}
              onChange={(next) => void handleServingsChange(next)}
            />
            <div class="actions-row">
              <button
                type="button"
                class="btn-pill btn-primary-tangerine"
                onclick={() => {
                  importOpen = true;
                }}
              >
                {recipeCount > 1 ? 'Guardar en mi recetario…' : 'Guardar en mi recetario'}
              </button>
              <button
                type="button"
                class="btn-pill btn-neutral"
                onclick={() => {
                  cookingMode = true;
                }}
              >
                Cocinar paso a paso
              </button>
            </div>
          </div>

          <div class="columns-two">
            <section aria-labelledby="share-ing-heading">
              <svelte:element this={showPackHeader ? 'h3' : 'h2'} id="share-ing-heading">
                Ingredientes
              </svelte:element>
              <ul class="ing-list">
                {#each scaled?.ingredients ?? [] as entry (entry.item.id)}
                  <li>
                    <strong class="qty-mono">
                      {entry.item.quantity_value !== null
                        ? `${Math.round(entry.item.quantity_value * 10) / 10} `
                        : ''}{entry.item.quantity_unit ?? ''}
                    </strong>
                    <span>{entry.item.display_text}</span>
                  </li>
                {/each}
              </ul>
            </section>

            <section aria-labelledby="share-steps-heading">
              <svelte:element this={showPackHeader ? 'h3' : 'h2'} id="share-steps-heading">
                Paso a paso
              </svelte:element>
              <ol class="steps-list">
                {#each recipeCard.doc.steps as step (step.step_number)}
                  <li>
                    <span class="step-num">{step.step_number}</span>
                    <div class="step-body">
                      <p>{step.instruction}</p>
                      <div class="step-chips">
                        {#if step.timer_seconds}
                          <span class="badge-pill badge-saffron">
                            ⏱ {Math.round(step.timer_seconds / 60)} min
                          </span>
                        {/if}
                        {#if step.temperature_celsius}
                          <span class="badge-pill badge-tangerine">
                            🔥 {step.temperature_celsius} °C
                          </span>
                        {/if}
                      </div>
                    </div>
                  </li>
                {/each}
              </ol>
            </section>
          </div>
        </article>

        <aside class="share-aside">
          {#if nutrition}
            <NutritionRingsCard {nutrition} />
          {/if}
        </aside>
      </main>
    {/if}
  </div>

  <ImportBundleModal
    {backend}
    open={importOpen}
    initialText={pageLink}
    onClose={closeImport}
    onImported={(result) => {
      if (result.saved.length > 0) savedSomething = true;
    }}
  />
{/if}

<style>
  .share-page {
    max-inline-size: 1200px;
    margin-inline: auto;
    padding: clamp(1rem, 2.5vw, 2rem);
    display: flex;
    flex-direction: column;
    gap: 1.25rem;
  }

  .share-topbar {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
  }

  .state-card {
    padding: 1.5rem;
  }

  .pack-header {
    display: flex;
    flex-direction: column;
    gap: 1rem;
    padding: clamp(1.1rem, 2.2vw, 1.6rem);
  }

  .pack-heading {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
  }

  .pack-list {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: 0.6rem;
  }

  .pack-item {
    inline-size: 100%;
    display: flex;
    align-items: center;
    gap: 0.7rem;
    padding: 0.55rem 0.7rem;
    border: 2px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }

  .pack-item:hover {
    border-color: var(--color-tangerine);
  }

  .pack-item:focus-visible {
    outline: 3px solid var(--color-tangerine);
    outline-offset: 2px;
  }

  .pack-item.is-selected {
    border-color: var(--color-tangerine);
    background: var(--color-tangerine-soft);
  }

  .pack-thumb {
    inline-size: 48px;
    aspect-ratio: 1 / 1;
    border-radius: var(--radius-sm);
    display: grid;
    place-items: center;
    overflow: hidden;
    flex-shrink: 0;
  }

  .pack-thumb img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .pack-item-text {
    display: flex;
    flex-direction: column;
    gap: 0.1rem;
    min-inline-size: 0;
  }

  .pack-item-text span {
    font-size: 0.85rem;
    color: var(--text-secondary);
  }

  .share-grid {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1.25rem;
    align-items: start;
  }

  @media (min-width: 960px) {
    .share-grid {
      grid-template-columns: 1.45fr 0.85fr;
    }
  }

  .recipe-main-card {
    display: flex;
    flex-direction: column;
    gap: 1.35rem;
    padding: clamp(1.25rem, 2.5vw, 2rem);
  }

  .hero-header {
    display: flex;
    flex-wrap: wrap;
    gap: 1.2rem;
    align-items: center;
  }

  .visual-thumb {
    inline-size: 112px;
    aspect-ratio: 1 / 1;
    border-radius: var(--radius-md);
    display: grid;
    place-items: center;
    overflow: hidden;
    flex-shrink: 0;
  }

  .visual-thumb img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .title-col {
    flex: 1 1 280px;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .meta-pills,
  .actions-row,
  .step-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  h1 {
    font-size: clamp(1.4rem, 2.6vw, 1.9rem);
    margin: 0;
  }

  .recipe-title {
    font-size: clamp(1.6rem, 3vw, 2.25rem);
    margin: 0;
  }

  .family-note {
    margin: 0;
    padding: 0.65rem 0.9rem;
    background: var(--color-saffron-soft);
    border-radius: var(--radius-sm);
    font-style: italic;
    color: var(--text-primary);
  }

  .toolbar-row {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.85rem;
    padding-block: 0.85rem;
    border-block: 1px solid var(--border-subtle);
  }

  .columns-two {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1.5rem;
  }

  @media (min-width: 760px) {
    .columns-two {
      grid-template-columns: 0.9fr 1.1fr;
    }
  }

  .ing-list,
  .steps-list {
    list-style: none;
    padding: 0;
    margin: 0.75rem 0 0;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }

  .ing-list li {
    display: flex;
    gap: 0.5rem;
    padding-block-end: 0.45rem;
    border-block-end: 1px dashed var(--border-subtle);
  }

  .qty-mono {
    font-family: var(--font-mono);
    color: var(--color-tangerine);
    white-space: nowrap;
  }

  .steps-list li {
    display: flex;
    gap: 0.75rem;
    align-items: flex-start;
  }

  .step-num {
    inline-size: 28px;
    block-size: 28px;
    border-radius: var(--radius-pill);
    background: var(--color-tangerine-soft);
    color: var(--color-tangerine);
    font-weight: 700;
    display: grid;
    place-items: center;
    flex-shrink: 0;
  }

  .step-body p {
    margin: 0 0 0.35rem;
  }
</style>
