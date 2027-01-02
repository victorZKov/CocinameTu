<script lang="ts">
  import type { Dictation, RecetarioBackend, WrittenRecipe } from '../types.js';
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
  }

  let {
    backend,
    voice,
    fields = $bindable(),
    fresh,
    dictating = $bindable(),
    onServings,
  }: Props = $props();

  let listening = $state({ title: false, ingredients: false, steps: false, note: false });

  $effect(() => {
    dictating = Object.values(listening).includes(true);
  });

  function setServings(servings: number): void {
    fields.servings = servings;
    onServings?.();
  }
</script>

{#if !dictating}
  <RecipeHelp {backend} {fields} {fresh} onChange={(next) => (fields = next)} />
{/if}
<p class="lead">Para guardarla hacen falta el nombre, los ingredientes y los pasos.</p>
<div class="field">
  <label for="e-title">Nombre del plato</label>
  <input id="e-title" type="text" required maxlength="140" bind:value={fields.title} />
  {#if voice}
    <VoiceButton
      {voice}
      section="title"
      label="Dictar otro nombre"
      value={fields.title}
      onChange={(text) => (fields.title = text)}
      bind:busy={listening.title}
    />
  {/if}
</div>
<PeopleStepper value={fields.servings} onChange={setServings} />
<div class="field">
  <label for="e-ing">Ingredientes, uno en cada línea</label>
  <textarea id="e-ing" rows="8" required bind:value={fields.ingredients}></textarea>
  {#if voice}
    <VoiceButton
      {voice}
      section="ingredients"
      label="Dictar otro ingrediente"
      value={fields.ingredients}
      onChange={(text) => (fields.ingredients = text)}
      onServings={setServings}
      bind:busy={listening.ingredients}
    />
  {/if}
</div>
<div class="field">
  <label for="e-steps">Pasos, uno en cada línea</label>
  <textarea id="e-steps" rows="10" required bind:value={fields.steps}></textarea>
  {#if voice}
    <VoiceButton
      {voice}
      section="steps"
      label="Dictar otro paso"
      value={fields.steps}
      onChange={(text) => (fields.steps = text)}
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
