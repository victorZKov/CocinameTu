<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import RecipeRow from '../components/RecipeRow.svelte';
  import type { SpaceRun } from '../spaceSync.js';
  import type { RecetarioBackend, RecipeCardItem, SpaceView } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    space: SpaceView;
    recipes: RecipeCardItem[];
    busy: boolean;
    run: SpaceRun;
    onAdd: () => void;
    onBack: () => void;
  }

  let { backend, space, recipes, busy, run, onAdd, onBack }: Props = $props();

  let mine = $derived(recipes.filter((item) => !item.read_only));
  let missing = $derived(
    mine.filter((item) => !item.spaces?.some((mark) => mark.space_id === space.space_id)),
  );

  function put(item: RecipeCardItem): void {
    void run(
      'No se ha podido poner en el buzón.',
      async () => backend.putRecipeInSpace?.(item.doc.id, space.space_id),
      `${item.doc.title} ya está en ${space.name}`,
    );
  }
</script>

<div class="page">
  <BackHeader {onBack} />
  <h1>¿Qué receta pones en {space.name}?</h1>
  {#if missing.length > 0}
    <p class="lead">Pulsa una receta y la verán todas las personas del buzón. Puedes poner varias.</p>
    <ul class="rows" aria-busy={busy}>
      {#each missing as item (item.doc.id)}
        <li><RecipeRow {item} onOpen={() => put(item)} action="Poner" /></li>
      {/each}
    </ul>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
      Listo
    </button>
  {:else if mine.length > 0}
    <p class="lead">Ya están todas tus recetas en este buzón.</p>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
      Listo
    </button>
  {:else}
    <p class="lead">Todavía no tienes recetas tuyas. Guarda una y podrás ponerla aquí.</p>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onAdd}>
      Añadir una receta
    </button>
  {/if}
</div>

<style>
  h1 {
    overflow-wrap: anywhere;
  }
</style>
