<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import ConfirmDialog from '../components/ConfirmDialog.svelte';
  import Icon from '../components/Icon.svelte';
  import NutritionRingsCard from '../components/NutritionRingsCard.svelte';
  import PeopleStepper from '../components/PeopleStepper.svelte';
  import VariantSuggestionDrawer from '../components/VariantSuggestionDrawer.svelte';
  import type {
    NutritionPerServingView,
    RecipeCardItem,
    ScaledRecipe,
    SubstitutionGoal,
    VariantSuggestionItem,
  } from '../types.js';

  interface Props {
    item: RecipeCardItem;
    scaled: ScaledRecipe | null;
    nutrition: NutritionPerServingView | null;
    selectedGoal: SubstitutionGoal | null;
    answeredGoal?: SubstitutionGoal | null;
    suggestions: VariantSuggestionItem[];
    savingVariant?: boolean;
    onBack: () => void;
    onServingsChange: (servings: number) => void;
    onSelectGoal: (goal: SubstitutionGoal) => void;
    onSaveVariant: () => void;
    onPhoto: (file: File) => void;
    onSend: () => void;
    onEdit: () => void;
    onDelete: () => void;
    onCook: () => void;
    onRate?: (rating: number | null) => void;
  }

  let {
    item,
    scaled,
    nutrition,
    selectedGoal,
    answeredGoal = null,
    suggestions,
    savingVariant = false,
    onBack,
    onServingsChange,
    onSelectGoal,
    onSaveVariant,
    onPhoto,
    onSend,
    onEdit,
    onDelete,
    onCook,
    onRate,
  }: Props = $props();

  let askDelete = $state(false);
  let photoInput: HTMLInputElement | undefined = $state();
  let servings = $derived(scaled?.target_servings ?? item.doc.servings_base);
  let ingredients = $derived(
    scaled ? scaled.ingredients.map((entry) => entry.item) : item.doc.ingredients,
  );
  let steps = $derived(scaled?.steps ?? item.doc.steps);
  let about = $derived(
    [
      item.total_minutes > 0 ? `Se hace en ${item.total_minutes} minutos` : '',
      item.times_cooked > 0
        ? `Cocinada ${item.times_cooked} ${item.times_cooked === 1 ? 'vez' : 'veces'}`
        : '',
      item.shared_by ? `Te la envió ${item.shared_by}` : '',
    ]
      .filter(Boolean)
      .join('. '),
  );

  function pickPhoto(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (file) onPhoto(file);
  }
</script>

<article class="page">
  <BackHeader {onBack} />

  {#if item.cover_data_url}
    <img class="cover" src={item.cover_data_url} alt={item.doc.title} />
  {/if}

  <header>
    <h1>{item.doc.title}</h1>
    {#if about}<p class="lead">{about}</p>{/if}
    {#if onRate}
      <div class="rating-row" role="group" aria-label="Valoración de la familia">
        <span class="rating-label">¿Qué tal sale?</span>
        <div class="stars">
          {#each [1, 2, 3, 4, 5] as star (star)}
            <button
              type="button"
              class={['star-btn', { filled: (item.family_rating ?? 0) >= star }]}
              aria-label={`${star} ${star === 1 ? 'estrella' : 'estrellas'}`}
              aria-pressed={item.family_rating === star}
              onclick={() => onRate(item.family_rating === star ? null : star)}
            >
              <Icon name="star" size={24} />
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </header>

  <div class="rounds">
    <button type="button" class="round" onclick={onSend}>
      <span><Icon name="send" size={28} /></span>
      Enviar
    </button>
    <button type="button" class="round" onclick={() => photoInput?.click()}>
      <span><Icon name="camera" size={28} /></span>
      {item.cover_data_url ? 'Cambiar foto' : 'Poner foto'}
    </button>
    <button type="button" class="round" onclick={onEdit}>
      <span><Icon name="write" size={28} /></span>
      Corregir
    </button>
    <button type="button" class="round" onclick={() => (askDelete = true)}>
      <span><Icon name="trash" size={28} /></span>
      Borrar
    </button>
  </div>
  <input
    bind:this={photoInput}
    type="file"
    accept="image/*"
    hidden
    aria-label="Elegir una foto del plato"
    onchange={pickPhoto}
  />

  {#if item.doc.author_note}
    <aside class="trick">
      <h2>El truco</h2>
      <p>{item.doc.author_note}</p>
    </aside>
  {/if}

  <section class="block" aria-labelledby="ing-title">
    <h2 id="ing-title">Ingredientes</h2>
    <PeopleStepper value={servings} onChange={onServingsChange} />
    <ul class="lines">
      {#each ingredients as ingredient (ingredient.id)}
        <li>{ingredient.display_text}</li>
      {/each}
    </ul>
    <div
      role="status"
      class={['notices', { 'visually-hidden': !scaled?.notices.length }]}
    >
      {#each scaled?.notices ?? [] as notice (notice)}
        <p class="lead">{notice}</p>
      {/each}
    </div>
  </section>

  <section class="block" aria-labelledby="steps-title">
    <h2 id="steps-title">Cómo se hace</h2>
    <ol class="lines steps">
      {#each steps as step (step.step_number)}
        <li><span class="step-text">{step.instruction}</span></li>
      {/each}
    </ol>
  </section>

  <details>
    <summary>Hacerla sin gluten, con menos grasa…</summary>
    <VariantSuggestionDrawer
      {selectedGoal}
      {answeredGoal}
      {suggestions}
      {savingVariant}
      {onSelectGoal}
      {onSaveVariant}
    />
  </details>
  <details>
    <summary>Calorías y alérgenos</summary>
    <NutritionRingsCard {nutrition} />
  </details>

  <div class="sticky">
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      data-cook
      onclick={onCook}
    >
      Empezar a cocinar
    </button>
  </div>
</article>

<ConfirmDialog
  open={askDelete}
  question="¿Borrar esta receta?"
  detail={`«${item.doc.title}» desaparecerá de tus recetas y no podrás recuperarla.`}
  yes="Sí, borrarla"
  no="No, dejarla"
  onNo={() => (askDelete = false)}
  onYes={() => {
    askDelete = false;
    onDelete();
  }}
/>

<style>
  .cover {
    inline-size: 100%;
    max-block-size: 20rem;
    object-fit: cover;
    border-radius: var(--radius-bento);
  }

  header {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .rating-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.6rem;
    margin-block-start: 0.25rem;
  }

  .rating-label {
    font-size: 0.98rem;
    color: var(--text-secondary);
    font-weight: 600;
  }

  .stars {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
  }

  .star-btn {
    display: grid;
    place-items: center;
    inline-size: min(2.5rem, 56px);
    block-size: min(2.5rem, 56px);
    border: 1px solid var(--border-subtle);
    border-radius: 50%;
    background: var(--bg-card);
    color: var(--text-secondary);
    cursor: pointer;
  }

  .star-btn.filled {
    border-color: var(--color-action);
    background: var(--color-saffron-soft);
    color: var(--color-action);
  }

  .star-btn.filled :global(svg path) {
    fill: currentColor;
  }

  .block,
  .notices {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
  }

  .trick {
    padding: 1rem 1.1rem;
    border-radius: var(--radius-md);
    background: var(--color-saffron-soft);
  }

  .trick h2 {
    font-family: var(--font-sans);
    font-size: 1rem;
    letter-spacing: normal;
    line-height: 1.5;
  }

  .lines {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 1.08rem;
  }

  .lines li {
    padding-block: 0.7rem;
    border-block-end: 1px solid var(--border-subtle);
  }

  .steps {
    counter-reset: step;
  }

  .steps li {
    counter-increment: step;
    display: flex;
    flex-wrap: wrap;
    gap: min(0.9rem, 20px);
  }

  /* Con la letra muy grande el texto pasa debajo del número y usa todo el ancho. */
  .step-text {
    flex: 1 1 8em;
    min-inline-size: 0;
  }

  .steps li::before {
    content: counter(step);
    flex: none;
    display: grid;
    place-items: center;
    inline-size: min(2rem, 48px);
    block-size: min(2rem, 48px);
    border-radius: 50%;
    background: var(--color-tangerine-soft);
    color: var(--color-action);
    font-weight: 800;
  }

  details {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
  }

  summary {
    padding: 1rem 1.1rem;
    font-weight: 700;
    cursor: pointer;
  }

  .sticky {
    position: sticky;
    inset-block-end: 0;
    margin-inline: -0.25rem;
    padding: 0.75rem 0.25rem calc(0.75rem + env(safe-area-inset-bottom, 0px));
    background: linear-gradient(transparent, var(--bg-canvas) 28%);
  }
</style>
