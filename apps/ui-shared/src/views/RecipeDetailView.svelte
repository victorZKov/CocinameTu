<script lang="ts">
  import CategoryIllustration from '../components/CategoryIllustration.svelte';
  import NutritionRingsCard from '../components/NutritionRingsCard.svelte';
  import ServingsStepper from '../components/ServingsStepper.svelte';
  import VariantSuggestionDrawer from '../components/VariantSuggestionDrawer.svelte';
  import type {
    Difficulty,
    NutritionPerServingView,
    RecipeCardItem,
    ScaledRecipe,
    SubstitutionGoal,
    VariantSuggestionItem,
  } from '../types.js';

  interface Props {
    recipeItem: RecipeCardItem;
    scaled: ScaledRecipe | null;
    nutrition: NutritionPerServingView | null;
    selectedGoal: SubstitutionGoal | null;
    suggestions: VariantSuggestionItem[];
    shareLinkUrl: string | null;
    onBack: () => void;
    onServingsChange: (servings: number) => void;
    onSelectVariantGoal: (goal: SubstitutionGoal) => void;
    onSaveVariant: () => void;
    onAttachPhoto: (dataUrl: string) => void;
    onShareRecipe: () => void;
    onStartCooking: () => void;
  }

  let {
    recipeItem,
    scaled,
    nutrition,
    selectedGoal,
    suggestions,
    shareLinkUrl,
    onBack,
    onServingsChange,
    onSelectVariantGoal,
    onSaveVariant,
    onAttachPhoto,
    onShareRecipe,
    onStartCooking,
  }: Props = $props();

  let fileInputEl: HTMLInputElement | undefined = $state();

  const difficultyLabel: Record<Difficulty, string> = {
    easy: 'Fácil',
    medium: 'Media',
    hard: 'Elaborada',
  };

  let currentServings = $derived(scaled?.target_servings ?? recipeItem.doc.servings_base);

  function scalingMicroTag(mode: string): string | null {
    if (currentServings === recipeItem.doc.servings_base) return null;
    if (mode === 'sublinear_spice') return 'Especias/picante ajustados suavemente';
    if (mode === 'leavening') return 'Levaduras escaladas con curva ^0.85';
    if (mode === 'fixed_frying') return 'Baño de fritura mantenido fijo';
    return null;
  }

  function handlePhotoPick(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === 'string') {
        onAttachPhoto(reader.result);
      }
    };
    reader.readAsDataURL(file);
  }
</script>

<article class="detail-stack">
  <div class="top-bar">
    <button type="button" class="btn-pill btn-neutral" onclick={onBack}>
      ← Volver al recetario
    </button>
    <button type="button" class="btn-pill btn-neutral" onclick={onShareRecipe}>
      🔐 Compartir enlace #key
    </button>
  </div>

  {#if shareLinkUrl}
    <div class="bento-card bento-mint share-banner" aria-live="polite">
      <div>
        <strong>Enlace cifrado post-cuántico generado (`XChaCha20-Poly1305`)</strong>
        <p class="share-url"><code>{shareLinkUrl}</code></p>
      </div>
    </div>
  {/if}

  <div class="visual-header {recipeItem.cover_data_url ? '' : 'bento-tangerine'}">
    {#if recipeItem.cover_data_url}
      <img src={recipeItem.cover_data_url} alt={recipeItem.doc.title} />
    {:else}
      <div class="illustrated-placeholder">
        <CategoryIllustration category={recipeItem.doc.category} size={82} />
        <button
          type="button"
          class="btn-pill btn-neutral add-photo-btn"
          onclick={() => fileInputEl?.click()}
        >
          📷 Añadir nuestra primera foto
        </button>
      </div>
    {/if}

    <input
      bind:this={fileInputEl}
      type="file"
      accept="image/*"
      class="visually-hidden"
      aria-label="Seleccionar fotografía para la receta"
      onchange={handlePhotoPick}
    />

    <span class="floating-meta">
      Favorito de casa · {recipeItem.total_minutes} min · {difficultyLabel[recipeItem.doc.difficulty]}
    </span>
  </div>

  <header class="editorial-block">
    <h1>{recipeItem.doc.title}</h1>

    {#if recipeItem.doc.author_note}
      <div class="bento-card bento-saffron family-note-card">
        <span class="note-kicker">✦ El truco de casa</span>
        <p>{recipeItem.doc.author_note}</p>
      </div>
    {/if}
  </header>

  <ServingsStepper
    servings={currentServings}
    baseServings={recipeItem.doc.servings_base}
    onChange={onServingsChange}
  />

  <div class="detail-columns">
    <section class="bento-card ingredients-card" aria-labelledby="ing-heading">
      <h2 id="ing-heading">Ingredientes</h2>
      <ul class="ing-list">
        {#if scaled}
          {#each scaled.ingredients as entry (entry.item.id)}
            <li>
              <div class="ing-main">
                <span>{entry.item.display_text}</span>
                {#if entry.item.normalized_grams !== null}
                  <code class="grams-chip">{Math.round(entry.item.normalized_grams)} g</code>
                {/if}
              </div>
              {#if scalingMicroTag(entry.item.scaling_mode)}
                <span class="badge-pill badge-saffron micro-tag">
                  {scalingMicroTag(entry.item.scaling_mode)}
                </span>
              {/if}
            </li>
          {/each}
        {:else}
          {#each recipeItem.doc.ingredients as ing (ing.id)}
            <li>
              <div class="ing-main">
                <span>{ing.display_text}</span>
                {#if ing.normalized_grams !== null}
                  <code class="grams-chip">{Math.round(ing.normalized_grams)} g</code>
                {/if}
              </div>
            </li>
          {/each}
        {/if}
      </ul>
    </section>

    <div class="right-col">
      <NutritionRingsCard {nutrition} />

      <section class="bento-card steps-preview" aria-labelledby="steps-heading">
        <h2 id="steps-heading">Pasos ({recipeItem.doc.steps.length})</h2>
        <ol class="steps-list">
          {#each recipeItem.doc.steps as st (st.step_number)}
            <li>
              <p>{st.instruction}</p>
              <div class="step-badges">
                {#if st.timer_seconds}
                  <span class="badge-pill badge-saffron">
                    ⏱ {Math.ceil(st.timer_seconds / 60)} min
                  </span>
                {/if}
                {#if st.temperature_celsius}
                  <span class="badge-pill badge-tangerine">
                    🔥 {st.temperature_celsius} °C
                  </span>
                {/if}
              </div>
            </li>
          {/each}
        </ol>
      </section>
    </div>
  </div>

  <VariantSuggestionDrawer
    {selectedGoal}
    {suggestions}
    onSelectGoal={onSelectVariantGoal}
    {onSaveVariant}
  />

  <div class="sticky-cook-cta">
    <button
      type="button"
      class="btn-pill btn-primary-tangerine start-cooking-btn"
      onclick={onStartCooking}
    >
      ¡Empezar a Cocinar! (Modo Manos Sucias)
    </button>
  </div>
</article>

<style>
  .detail-stack {
    display: flex;
    flex-direction: column;
    gap: 1.15rem;
  }

  .top-bar {
    display: flex;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 0.6rem;
  }

  .share-banner {
    padding: 0.95rem 1.15rem;
  }

  .share-url {
    font-size: 0.8rem;
    margin-block-start: 0.3rem;
  }

  .visual-header {
    position: relative;
    aspect-ratio: 16 / 10;
    max-block-size: 320px;
    border-radius: var(--radius-bento);
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--border-subtle);
  }

  .visual-header img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .illustrated-placeholder {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.85rem;
  }

  .floating-meta {
    position: absolute;
    inset-block-end: 0.85rem;
    inset-inline-start: 0.85rem;
    background: rgba(255, 253, 249, 0.95);
    border-radius: var(--radius-pill);
    padding: 0.35rem 0.85rem;
    font-size: 0.82rem;
    font-weight: 800;
    box-shadow: var(--shadow-bento);
  }

  .editorial-block {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
  }

  h1 {
    font-size: clamp(1.55rem, 2.8vw, 1.95rem);
    font-weight: 700;
  }

  .family-note-card {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }

  .note-kicker {
    font-size: 0.8rem;
    font-weight: 800;
    color: var(--color-saffron-ink);
  }

  .detail-columns {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1rem;
  }

  @media (min-width: 860px) {
    .detail-columns {
      grid-template-columns: 1fr 1.15fr;
      align-items: start;
    }
  }

  .right-col {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  .ingredients-card h2,
  .steps-preview h2 {
    font-size: 1.15rem;
    margin-block-end: 0.75rem;
  }

  .ing-list {
    list-style: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 0.65rem;
  }

  .ing-list li {
    border-block-end: 1px dashed var(--border-subtle);
    padding-block-end: 0.55rem;
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .ing-main {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 0.6rem;
  }

  .grams-chip {
    font-size: 0.8rem;
    color: var(--text-secondary);
    background: var(--bg-canvas);
    padding: 0.15rem 0.5rem;
    border-radius: var(--radius-pill);
    white-space: nowrap;
  }

  .micro-tag {
    align-self: flex-start;
    font-size: 0.74rem;
  }

  .steps-list {
    margin: 0;
    padding-inline-start: 1.25rem;
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
  }

  .step-badges {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    margin-block-start: 0.35rem;
  }

  .sticky-cook-cta {
    position: sticky;
    inset-block-end: calc(88px + env(safe-area-inset-bottom, 0px));
    z-index: 10;
  }

  @media (min-width: 768px) {
    .sticky-cook-cta {
      inset-block-end: 1.25rem;
    }
  }

  .start-cooking-btn {
    inline-size: 100%;
    font-size: 1.05rem;
  }
</style>
