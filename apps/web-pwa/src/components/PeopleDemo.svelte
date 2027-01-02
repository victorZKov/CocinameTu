<script lang="ts">
  import { PeopleStepper, type WrittenRecipe } from '@recetario/ui-shared';
  import type { WasmPwaBackend } from '../wasmBackend.js';

  let { backend }: { backend: WasmPwaBackend } = $props();

  const recipe: WrittenRecipe = {
    title: 'Lentejas de mamá',
    servings: 4,
    ingredients: '300 g de lentejas\n1 chorizo\n2 zanahorias\n1 cebolla\n1 hoja de laurel',
    steps: 'Lo cueces todo a fuego lento 45 minutos.',
    note: '',
  };

  let people = $state(4);
  let lines = $state.raw(recipe.ingredients.split('\n'));

  async function change(next: number): Promise<void> {
    const before = people;
    people = next;
    try {
      const scaled = await backend.ingredientsFor(recipe, next);
      if (people === next) lines = scaled;
    } catch {
      if (people === next) people = before;
    }
  }
</script>

<div class="table">
  <PeopleStepper value={people} onChange={(next) => void change(next)} />
  <ul aria-live="polite">
    {#each lines as line, i (i)}<li>{line}</li>{/each}
  </ul>
</div>

<style>
  .table {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1.2rem;
    inline-size: min(100%, 27rem);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    font-family: var(--font-display);
    /* El tope en `vw` solo actúa con la letra ampliada en pantallas estrechas: «zanahorias»
       tiene que caber entera. */
    font-size: min(clamp(1.5rem, 4.5vw, 2.1rem), 13vw);
    overflow-wrap: anywhere;
    font-weight: 700;
    line-height: 1.3;
  }
</style>
