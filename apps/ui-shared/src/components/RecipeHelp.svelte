<script lang="ts">
  import { untrack } from 'svelte';
  import type {
    RecetarioBackend,
    RecipeReview,
    RecipeSuggestion,
    WrittenRecipe,
  } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    fields: WrittenRecipe;
    /** Receta nueva: el texto se ordena solo la primera vez. En una guardada hay que pedirlo. */
    fresh: boolean;
    onChange: (fields: WrittenRecipe) => void;
    /** Cuántas propuestas y avisos hay en el último repaso. */
    onCounts: (proposals: number, advice: number) => void;
  }

  let { backend, fields, fresh, onChange, onCounts }: Props = $props();

  let review = $state.raw<RecipeReview | null>(null);
  let before = $state.raw<WrittenRecipe | null>(null);
  // svelte-ignore state_referenced_locally
  let tidyPending = fresh;

  let amounts = $derived(review?.suggestions.filter((s) => s.place === 'ingredients') ?? []);
  let steps = $derived(review?.suggestions.filter((s) => s.place === 'steps') ?? []);

  $effect(() => {
    const now = $state.snapshot(fields);
    let current = true;
    const timer = setTimeout(
      () => {
        void backend
          .reviewRecipe(now)
          .then((next) => {
            if (!current) return;
            review = next;
            onCounts(next.suggestions.length, next.advice.length);
            if (tidyPending && next.untidy) onChange(next.tidy);
            tidyPending = false;
          })
          // Sin repaso la receta se puede guardar igual.
          .catch(() => undefined);
      },
      untrack(() => review) ? 350 : 0,
    );
    return () => {
      current = false;
      clearTimeout(timer);
    };
  });

  async function accept(chosen: RecipeSuggestion[]): Promise<void> {
    const now = $state.snapshot(fields);
    const next = await backend.applySuggestions(now, chosen).catch(() => null);
    if (!next) return;
    before = now;
    onChange(next);
  }

  function undo(): void {
    if (before) onChange(before);
    before = null;
  }
</script>

{#snippet list(items: RecipeSuggestion[])}
  <ul>
    {#each items as item (item.place + item.before + item.after)}
      <li>
        <span>
          <strong>{item.after}</strong>
          {#if item.why}<small>{item.why}</small>{/if}
        </span>
        <button
          type="button"
          class="btn-pill btn-neutral"
          aria-label={`Poner: ${item.after}`}
          onclick={() => void accept([item])}
        >
          Poner
        </button>
      </li>
    {/each}
  </ul>
  {#if items.length > 1}
    <button type="button" class="btn-pill btn-neutral wide" onclick={() => void accept(items)}>
      Ponerlo todo
    </button>
  {/if}
{/snippet}

{#if review && (amounts.length > 0 || steps.length > 0 || review.advice.length > 0 || before || (review.untidy && !fresh))}
  <section class="help" aria-labelledby="help-title">
    <h2 id="help-title">Te ayudamos a completarla</h2>

    {#if amounts.length > 0}
      <h3>Ingredientes</h3>
      <p>
        Lo que se suele echar para {fields.servings === 1
          ? '1 persona'
          : `${fields.servings} personas`}. Si tú le echas otra cantidad, cámbiala.
      </p>
      {@render list(amounts)}
    {/if}

    {#if steps.length > 0}
      <h3>Pasos</h3>
      <p>Faltaba el tiempo o el calor del horno. Esto es lo habitual.</p>
      {@render list(steps)}
    {/if}

    {#if review.untidy && !fresh}
      <button
        type="button"
        class="btn-pill btn-neutral wide"
        onclick={() => {
          before = $state.snapshot(fields);
          if (review) onChange(review.tidy);
        }}
      >
        Arreglar las mayúsculas y los puntos
      </button>
    {/if}

    {#if before}
      <button type="button" class="btn-pill btn-plain wide" onclick={undo}>
        Deshacer lo último
      </button>
    {/if}

    {#if review.advice.length > 0}
      <h3>Míralo otra vez</h3>
      <ul class="advice">
        {#each review.advice as text (text)}<li>{text}</li>{/each}
      </ul>
      <p>Si está bien así, guárdala igual.</p>
    {/if}
  </section>
{/if}

<style>
  .help {
    display: grid;
    gap: 0.7rem;
    padding: 1rem 1.2rem;
    border-radius: var(--radius-md);
    background: var(--color-saffron-soft);
  }

  h3,
  p {
    margin: 0;
  }

  ul {
    display: grid;
    gap: 0.6rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.8rem;
    font-size: 1.1rem;
  }

  li small {
    display: block;
  }

  li button {
    flex: none;
  }

  .advice {
    padding-inline-start: 1.3rem;
    list-style: disc;
  }

  .advice li {
    display: list-item;
    font-weight: 700;
  }
</style>
