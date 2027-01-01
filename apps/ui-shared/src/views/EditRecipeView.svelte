<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import PeopleStepper from '../components/PeopleStepper.svelte';
  import type { RecetarioBackend, RecipeCardItem, WrittenRecipe } from '../types.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    recipeId: string;
    onBack: () => void;
    onSaved: (item: RecipeCardItem) => void;
  }

  let { backend, recipeId, onBack, onSaved }: Props = $props();

  let fields = $state<WrittenRecipe | null>(null);
  let busy = $state(false);
  let error = $state('');

  $effect(() => {
    void backend
      .writtenFields(recipeId)
      .then((loaded) => (fields = loaded))
      .catch(() => (error = 'No se ha podido abrir la receta.'));
  });

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!fields || busy) return;
    busy = true;
    error = '';
    try {
      onSaved(await backend.saveWrittenRecipe(fields, recipeId));
    } catch (err) {
      error = userMessage(err, 'No se ha podido guardar. Revisa los ingredientes y los pasos.');
    } finally {
      busy = false;
    }
  }
</script>

<form class="page" onsubmit={save}>
  <BackHeader {onBack} label="Volver sin cambiar nada" />
  <h1>Corregir la receta</h1>

  {#if fields}
    <div class="field">
      <label for="e-title">Nombre del plato</label>
      <input id="e-title" type="text" required maxlength="140" bind:value={fields.title} />
    </div>
    <PeopleStepper value={fields.servings} onChange={(n) => fields && (fields.servings = n)} />
    <div class="field">
      <label for="e-ing">Ingredientes, uno en cada línea</label>
      <textarea id="e-ing" rows="8" required bind:value={fields.ingredients}></textarea>
    </div>
    <div class="field">
      <label for="e-steps">Pasos, uno en cada línea</label>
      <textarea id="e-steps" rows="10" required bind:value={fields.steps}></textarea>
    </div>
    <div class="field">
      <label for="e-note">Truco (si tiene)</label>
      <textarea id="e-note" rows="3" bind:value={fields.note}></textarea>
    </div>
  {/if}

  {#if error}<p class="error-text" role="alert">{error}</p>{/if}

  <button
    type="submit"
    class="btn-pill btn-primary-tangerine main-action"
    disabled={busy || !fields}
  >
    {busy ? 'Guardando…' : 'Guardar los cambios'}
  </button>
</form>
