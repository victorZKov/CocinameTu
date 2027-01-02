<script lang="ts">
  import { tick, untrack } from 'svelte';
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

  let section = $state<HTMLElement>();
  /** Lo que se acaba de cambiar, para el lector de pantalla. */
  let said = $state('');
  /** Tras usar un botón, la sección no se quita: el foco tiene que quedarse dentro. */
  let acted = $state(false);
  /** Posición del «Poner» que recibirá el foco cuando llegue el repaso nuevo. */
  let refocus: number | null = null;

  async function placeFocus(at: number): Promise<void> {
    await tick();
    const active = document.activeElement;
    // Si la persona ya está en otra parte, el foco no se mueve.
    if (!section || (active !== document.body && !section.contains(active))) return;
    const pending = section.querySelectorAll<HTMLElement>('[data-add]');
    const target =
      pending[Math.min(at, pending.length - 1)] ??
      section.querySelector<HTMLElement>('[data-undo]') ??
      section.querySelector<HTMLElement>('h2');
    target?.focus();
  }

  function changed(next: WrittenRecipe, message: string, at: number): void {
    acted = true;
    refocus = at;
    said = message;
    onChange(next);
  }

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
            if (refocus !== null) void placeFocus(refocus);
            refocus = null;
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

  async function accept(chosen: RecipeSuggestion[], button: EventTarget | null): Promise<void> {
    const buttons = [...(section?.querySelectorAll('[data-add]') ?? [])];
    const at = Math.max(buttons.indexOf(button as Element), 0);
    const now = $state.snapshot(fields);
    said = '';
    const next = await backend.applySuggestions(now, chosen).catch(() => null);
    if (!next) return;
    before = now;
    changed(next, `Añadido: ${chosen.map((item) => item.after).join(', ')}`, at);
  }

  function undo(): void {
    if (before) changed(before, 'Se ha deshecho lo último.', 0);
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
          data-add
          onclick={(event) => void accept([item], event.currentTarget)}
        >
          Poner
        </button>
      </li>
    {/each}
  </ul>
  {#if items.length > 1}
    <button type="button" class="btn-pill btn-neutral wide" onclick={() => void accept(items, null)}>
      Ponerlo todo
    </button>
  {/if}
{/snippet}

<p class="visually-hidden" role="status">{said}</p>

{#if review && (amounts.length > 0 || steps.length > 0 || review.advice.length > 0 || before || acted || (review.untidy && !fresh))}
  <section class="help" aria-labelledby="help-title" bind:this={section}>
    <h2 id="help-title" tabindex="-1">Te ayudamos a completarla</h2>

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
          if (review) changed(review.tidy, 'Texto arreglado.', 0);
        }}
      >
        Arreglar las mayúsculas y los puntos
      </button>
    {/if}

    {#if before}
      <button type="button" class="btn-pill btn-plain wide" data-undo onclick={undo}>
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
    grid-template-columns: minmax(0, 1fr);
    overflow-wrap: anywhere;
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
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.8rem;
    font-size: 1.1rem;
  }

  li span {
    flex: 1 1 9rem;
    min-inline-size: 0;
  }

  li small {
    display: block;
  }

  li button {
    flex: none;
    max-inline-size: 100%;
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
