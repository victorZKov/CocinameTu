<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import RecipeFields from '../components/RecipeFields.svelte';
  import type { Dictation, RecetarioBackend, RecipeCardItem, WrittenRecipe } from '../types.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    /** Dictado, si el móvil puede escuchar. */
    voice: Dictation | null;
    recipeId: string;
    /** Nombres de los buzones en los que está. */
    sharedIn?: string;
    onBack: () => void;
    onSaved: (item: RecipeCardItem) => void;
  }

  let { backend, voice, recipeId, sharedIn = '', onBack, onSaved }: Props = $props();

  let fields = $state<WrittenRecipe | null>(null);
  let busy = $state(false);
  let dictating = $state(false);
  let error = $state('');
  let form = $state<ReturnType<typeof RecipeFields>>();

  $effect(() => {
    void backend
      .writtenFields(recipeId)
      .then((loaded) => (fields = loaded))
      .catch(() => (error = 'No se ha podido abrir la receta.'));
  });

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!fields || busy || dictating) return;
    busy = true;
    error = '';
    try {
      if (form && !(await form.complete())) return;
      onSaved(await backend.saveWrittenRecipe(fields, recipeId));
    } catch (err) {
      error = userMessage(err, 'No se ha podido guardar. Revisa los ingredientes y los pasos.');
    } finally {
      busy = false;
    }
  }
</script>

<form class="page" novalidate onsubmit={save}>
  <BackHeader {onBack} label="Volver sin cambiar nada" />
  <h1>Corregir la receta</h1>
  {#if sharedIn}
    <p class="lead">Está en {sharedIn}. Lo que cambies, cambia también para las demás personas.</p>
  {/if}
  <p class="visually-hidden" role="status">{busy ? 'Guardando…' : ''}</p>

  {#if fields}
    <RecipeFields bind:this={form} {backend} {voice} fresh={false} bind:fields bind:dictating />
  {/if}

  {#if error}<p class="error-text" role="alert">{error}</p>{/if}

  <button
    type="submit"
    class="btn-pill btn-primary-tangerine main-action"
    disabled={dictating || !fields}
    aria-disabled={busy}
  >
    {busy ? 'Guardando…' : 'Guardar los cambios'}
  </button>
</form>
