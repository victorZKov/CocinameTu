<script lang="ts">
  import {
    ActiveCookingView,
    CategoryIllustration,
    NutritionRingsCard,
    ServingsStepper,
    type NutritionPerServingView,
    type RecipeCardItem,
    type ScaledRecipe,
  } from '@recetario/ui-shared';
  import type { WasmPwaBackend } from '../wasmBackend.js';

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
  let recipeCard = $state<RecipeCardItem | null>(null);
  let scaled = $state<ScaledRecipe | null>(null);
  let nutrition = $state<NutritionPerServingView | null>(null);
  let cookingMode = $state(false);
  let statusBanner = $state<string | null>(null);

  async function loadSharedRecipe(): Promise<void> {
    loading = true;
    errorMessage = null;
    try {
      const cleanKey = fragmentHash.replace(/^#/, '').trim();
      if (!cleanKey) {
        throw new Error(
          'Falta la clave de descifrado en el fragmento #key de la URL (el servidor nunca recibe la clave).',
        );
      }
      const decrypted = await backend.decryptPublicShareRoute(shareId, cleanKey);
      recipeCard = decrypted;
      const [sc, nut] = await Promise.all([
        backend.scaleRecipe(decrypted.doc, decrypted.doc.servings_base),
        backend.analyzeNutrition(decrypted.doc),
      ]);
      scaled = sc;
      nutrition = nut;
    } catch (err) {
      errorMessage =
        err instanceof Error
          ? err.message
          : 'No se pudo descifrar el enlace compartido en el navegador.';
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void shareId;
    void fragmentHash;
    void loadSharedRecipe();
  });

  async function handleServingsChange(nextServings: number): Promise<void> {
    if (!recipeCard) return;
    scaled = await backend.scaleRecipe(recipeCard.doc, nextServings);
  }

  function exportRecipeJson(): void {
    if (!recipeCard) return;
    const blob = new Blob([JSON.stringify(recipeCard.doc, null, 2)], {
      type: 'application/json;charset=utf-8',
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `${recipeCard.slug}.recipe.json`;
    a.click();
    URL.revokeObjectURL(url);
    statusBanner = `Receta exportada localmente como ${recipeCard.slug}.recipe.json`;
  }

  async function saveIntoPrivateWorkspace(): Promise<void> {
    if (!recipeCard) return;
    await backend.savePublicRecipeToWorkspace(recipeCard);
    onSavedToPrivateApp();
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
      <button type="button" class="btn-pill btn-neutral" onclick={onGoHome}>
        ← Portada cocinametu.es
      </button>
      <span class="badge-pill badge-mint">
        🔐 Descifrado XChaCha20-Poly1305 en tu navegador (`#key` nunca sale del cliente)
      </span>
    </header>

    {#if statusBanner}
      <div class="bento-card bento-mint status-banner" role="status" aria-live="polite">
        {statusBanner}
      </div>
    {/if}

    {#if loading}
      <section class="bento-card state-card" aria-live="polite">
        <h1>Descifrando receta familiar en WebAssembly...</h1>
        <p>Verificando etiqueta Poly1305 y descomprimiendo en memoria local.</p>
      </section>
    {:else if errorMessage}
      <section class="bento-card bento-berry state-card" role="alert">
        <h1>No se pudo abrir el enlace `#key`</h1>
        <p>{errorMessage}</p>
        <div class="actions-row">
          <button type="button" class="btn-pill btn-primary-tangerine" onclick={onGoHome}>
            Volver a cocinametu.es
          </button>
        </div>
      </section>
    {:else if recipeCard}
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
                <span class="badge-pill badge-tangerine">{recipeCard.total_minutes} min totales</span>
                <span class="badge-pill badge-saffron">
                  {recipeCard.doc.servings_base} raciones base
                </span>
              </div>
              <h1>{recipeCard.doc.title}</h1>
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
                  cookingMode = true;
                }}
              >
                🍳 Modo Cocina (WakeLock)
              </button>
              <button type="button" class="btn-pill btn-neutral" onclick={exportRecipeJson}>
                ⬇ Exportar JSON
              </button>
              <button
                type="button"
                class="btn-pill btn-soft-mint"
                onclick={() => void saveIntoPrivateWorkspace()}
              >
                + Guardar en Área Familiar
              </button>
            </div>
          </div>

          <div class="columns-two">
            <section aria-labelledby="share-ing-heading">
              <h2 id="share-ing-heading">Ingredientes escalados</h2>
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
              <h2 id="share-steps-heading">Paso a paso</h2>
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

  .status-banner,
  .state-card {
    padding: 1.5rem;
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
    font-size: clamp(1.6rem, 3vw, 2.25rem);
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
