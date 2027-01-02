<script lang="ts">
  import { tick } from 'svelte';
  import type { Dictation, RecetarioBackend, RecipeReview, WrittenRecipe } from '../types.js';
  import PeopleStepper from './PeopleStepper.svelte';
  import RecipeHelp from './RecipeHelp.svelte';
  import VoiceButton from './VoiceButton.svelte';

  interface Props {
    backend: RecetarioBackend;
    /** Dictado, si el móvil puede escuchar. */
    voice: Dictation | null;
    fields: WrittenRecipe;
    /** La receta aún no está guardada. */
    fresh: boolean;
    /** Se está dictando en alguna casilla. */
    dictating: boolean;
    onServings?: () => void;
    /** Qué casillas no pueden quedar en blanco. */
    need?: string;
  }

  let {
    backend,
    voice,
    fields = $bindable(),
    fresh,
    dictating = $bindable(),
    onServings,
    need = 'Para guardarla hacen falta el nombre, los ingredientes y los pasos.',
  }: Props = $props();

  let proposals = $state(0);
  let advice = $state(0);
  // Solo cambia cuando cambian los números, así el lector no lo repite en cada pulsación.
  let summary = $derived.by(() => {
    const parts = [
      proposals > 0 && `${proposals} ${proposals === 1 ? 'propuesta' : 'propuestas'}`,
      advice > 0 && `${advice} ${advice === 1 ? 'aviso' : 'avisos'}`,
    ].filter(Boolean);
    return parts.length > 0 ? `Hay ${parts.join(' y ')} encima del nombre del plato.` : '';
  });

  let listening = $state({ title: false, ingredients: false, steps: false, note: false });

  $effect(() => {
    dictating = Object.values(listening).includes(true);
  });

  function setServings(servings: number): void {
    fields.servings = servings;
    onServings?.();
  }

  type Required = RecipeReview['blank'][number];
  const inputs: Record<Required, string> = {
    title: 'e-title',
    ingredients: 'e-ing',
    steps: 'e-steps',
  };
  let blank = $state<Required[]>([]);

  function filled(field: Required): void {
    blank = blank.filter((other) => other !== field);
  }

  /** Antes de guardar: marca las casillas en blanco y lleva el foco a la primera. */
  export async function complete(): Promise<boolean> {
    // Si el repaso falla, el guardado dará su propio aviso.
    const review = await backend.reviewRecipe($state.snapshot(fields)).catch(() => null);
    blank = review?.blank ?? [];
    const [first] = blank;
    if (!first) return true;
    await tick();
    document.getElementById(inputs[first])?.focus();
    return false;
  }
</script>

<p class="visually-hidden" role="status">{summary}</p>
{#if !dictating}
  <RecipeHelp
    {backend}
    {fields}
    {fresh}
    onChange={(next) => (fields = next)}
    onCounts={(nextProposals, nextAdvice) => {
      proposals = nextProposals;
      advice = nextAdvice;
    }}
  />
{/if}
<p class="lead">{need}</p>
<div class="field">
  <label for="e-title">Nombre del plato</label>
  <input
    id="e-title" type="text" required maxlength="140"
    aria-invalid={blank.includes('title')}
    aria-describedby="e-title-error"
    oninput={() => filled('title')}
    bind:value={fields.title}
  />
  {#if blank.includes('title')}
    <p id="e-title-error" class="error-text">Falta el nombre del plato. Escríbelo aquí.</p>
  {/if}
  {#if voice}
    <VoiceButton
      {voice}
      section="title"
      label="Dictar otro nombre"
      value={fields.title}
      onChange={(text) => {
        fields.title = text;
        filled('title');
      }}
      bind:busy={listening.title}
    />
  {/if}
</div>
<PeopleStepper value={fields.servings} onChange={setServings} />
<div class="field">
  <label for="e-ing">Ingredientes, uno en cada línea</label>
  <textarea
    id="e-ing" rows="8" required
    aria-invalid={blank.includes('ingredients')}
    aria-describedby="e-ing-error"
    oninput={() => filled('ingredients')}
    bind:value={fields.ingredients}
  ></textarea>
  {#if blank.includes('ingredients')}
    <p id="e-ing-error" class="error-text">Faltan los ingredientes. Escribe al menos uno.</p>
  {/if}
  {#if voice}
    <VoiceButton
      {voice}
      section="ingredients"
      label="Dictar otro ingrediente"
      value={fields.ingredients}
      onChange={(text) => {
        fields.ingredients = text;
        filled('ingredients');
      }}
      onServings={setServings}
      bind:busy={listening.ingredients}
    />
  {/if}
</div>
<div class="field">
  <label for="e-steps">Pasos, uno en cada línea</label>
  <textarea
    id="e-steps" rows="10" required
    aria-invalid={blank.includes('steps')}
    aria-describedby="e-steps-error"
    oninput={() => filled('steps')}
    bind:value={fields.steps}
  ></textarea>
  {#if blank.includes('steps')}
    <p id="e-steps-error" class="error-text">Faltan los pasos. Escribe al menos uno.</p>
  {/if}
  {#if voice}
    <VoiceButton
      {voice}
      section="steps"
      label="Dictar otro paso"
      value={fields.steps}
      onChange={(text) => {
        fields.steps = text;
        filled('steps');
      }}
      bind:busy={listening.steps}
    />
  {/if}
</div>
<div class="field">
  <label for="e-note">Truco (si tiene)</label>
  <textarea id="e-note" rows="3" bind:value={fields.note}></textarea>
  {#if voice}
    <VoiceButton
      {voice}
      section="note"
      label="Dictar el truco"
      value={fields.note}
      onChange={(text) => (fields.note = text)}
      bind:busy={listening.note}
    />
  {/if}
</div>
