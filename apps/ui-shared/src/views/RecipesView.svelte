<script lang="ts">
  import Icon from '../components/Icon.svelte';
  import RecipeRow from '../components/RecipeRow.svelte';
  import type { RecetarioBackend, RecipeCardItem, SpaceView } from '../types.js';
  import { focusHeading } from '../focusHeading.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    recipes: RecipeCardItem[];
    onAdd: () => void;
    onOpen: (id: string) => void;
    /** Buzones en los que se está. */
    spaces?: SpaceView[];
    /** `mine` o el `space_id` de un buzón. Sin él, todas. */
    filter?: string;
    onFilter?: (filter: string | undefined) => void;
    onOpenSpace?: (spaceId: string) => void;
  }

  let {
    backend,
    recipes,
    onAdd,
    onOpen,
    spaces = [],
    filter,
    onFilter,
    onOpenSpace,
  }: Props = $props();

  const kinds = [
    { label: 'De cuchara', query: 'plato de cuchara sopa guiso' },
    { label: 'Rápidas', query: 'rapido en menos de 20 minutos' },
    { label: 'Postres', query: 'postres dulces caseros' },
    { label: 'Sin gluten', query: 'sin gluten' },
  ];

  let query = $state('');
  let kind = $state<string | null>(null);
  let found = $state<RecipeCardItem[] | null>(null);
  let searchError = $state<string | null>(null);
  let lastSearch = 0;

  $effect(() => {
    void recipes;
    const text = [query.trim(), kind ?? ''].filter(Boolean).join(' ');
    const id = ++lastSearch;
    searchError = null;
    if (!text) {
      found = null;
      return;
    }
    void (async () => {
      try {
        const result = await backend.searchHybrid(text, kind);
        if (id === lastSearch) found = result.items;
      } catch (err) {
        if (id !== lastSearch) return;
        found = null;
        searchError = userMessage(err, 'No se ha podido buscar ahora mismo. Prueba otra vez.');
      }
    })();
  });

  let owners = $derived(
    spaces.length === 0
      ? []
      : [
          { id: undefined, label: 'Todas' },
          { id: 'mine', label: 'Solo mías' },
          ...spaces.map((space) => ({ id: space.space_id, label: space.name })),
        ],
  );
  /** Un filtro de un buzón en el que ya no se está equivale a todas. */
  let owner = $derived(filter ? owners.find((option) => option.id === filter) : undefined);
  let openSpace = $derived(spaces.find((space) => space.space_id === owner?.id));

  function belongs(item: RecipeCardItem): boolean {
    if (!owner) return true;
    if (owner.id === 'mine') return !item.read_only;
    return item.spaces?.some((mark) => mark.space_id === owner.id) ?? false;
  }

  let shown = $derived((found ?? recipes).filter(belongs));
  let root = $state<HTMLElement>();

  // Nombra el filtro para que el aviso cambie, y se vuelva a leer, al pasar de uno a otro.
  let result = $derived.by(() => {
    if (!found && !owner) return '';
    const names = [kinds.find((option) => option.query === kind)?.label, owner?.label]
      .filter(Boolean)
      .map((label) => `«${label}»`)
      .join(' y ');
    if (shown.length === 0) {
      if (!found) return `Todavía no hay recetas en ${names}.`;
      return names
        ? `No hemos encontrado ninguna receta así en ${names}.`
        : 'No hemos encontrado ninguna receta así.';
    }
    if (!found) return `${shown.length === 1 ? '1 receta' : `${shown.length} recetas`} en ${names}`;
    const count = shown.length === 1 ? '1 receta encontrada' : `${shown.length} recetas encontradas`;
    return names ? `${count} en ${names}` : count;
  });
</script>

<div class="page" bind:this={root}>
  <h1>Tus recetas</h1>

  <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onAdd}>
    <Icon name="plus" size={24} />
    Añadir una receta
  </button>

  {#if recipes.length > 0}
    <div class="search">
      <Icon name="search" size={24} />
      <input
        type="search"
        aria-label="Buscar una receta"
        placeholder="Buscar una receta"
        bind:value={query}
      />
    </div>

    {#if owners.length > 0}
      <div class="kinds" role="group" aria-label="De quién son las recetas">
        {#each owners as option (option.id)}
          <button
            type="button"
            aria-pressed={owner?.id === option.id}
            onclick={() => onFilter?.(option.id)}
          >
            {option.label}
          </button>
        {/each}
      </div>
    {/if}

    <div class="kinds">
      {#each kinds as option (option.label)}
        <button
          type="button"
          aria-pressed={kind === option.query}
          onclick={() => (kind = kind === option.query ? null : option.query)}
        >
          {option.label}
        </button>
      {/each}
    </div>
  {/if}

  {#if searchError}
    <p class="error-text" role="alert">{searchError}</p>
  {/if}

  <p class={result ? 'lead' : 'visually-hidden'} role="status">{result}</p>

  {#if openSpace && onOpenSpace}
    {const space = $derived(openSpace)}
    <button
      type="button"
      class="btn-pill btn-plain wide"
      onclick={() => onOpenSpace(space.space_id)}
    >
      Ver el buzón {space.name}
    </button>
  {/if}

  {#if shown.length > 0}
    <ul class="rows">
      {#each shown as item (item.doc.id)}
        <li><RecipeRow {item} onOpen={() => onOpen(item.doc.id)} /></li>
      {/each}
    </ul>
  {:else if recipes.length > 0}
    <button
      type="button"
      class="btn-pill btn-neutral wide"
      onclick={() => {
        query = '';
        kind = null;
        onFilter?.(undefined);
        // El botón desaparece al volver la lista.
        void focusHeading(root);
      }}
    >
      Ver todas
    </button>
  {:else}
    <p class="lead">Todavía no tienes ninguna.</p>
  {/if}
</div>

<style>
  .search {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding-inline: 1rem;
    border: 2px solid #8a7f74;
    border-radius: var(--radius-pill);
    background: var(--bg-card);
  }

  .search:focus-within {
    outline: 3px solid var(--focus-ring);
    outline-offset: 3px;
    box-shadow: 0 0 0 3px var(--focus-ring-halo);
  }

  /* El anillo lo dibuja la caja entera; el del campo taparía su borde. */
  .search input:focus-visible {
    box-shadow: none !important;
  }

  .search input {
    flex: 1;
    min-inline-size: 0;
    min-block-size: 3.2rem;
    border: 0;
    outline: 0;
    background: none;
    color: var(--text-primary);
  }

  .kinds {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .kinds button {
    max-inline-size: 100%;
    padding-inline: 1rem;
    padding-block: 0.35rem;
    border: 1px solid var(--border-subtle);
    border-radius: 1.6rem;
    background: var(--bg-card);
    color: var(--text-primary);
    font-weight: 700;
    overflow-wrap: anywhere;
    cursor: pointer;
  }

  .kinds button[aria-pressed='true'] {
    background: var(--text-primary);
    color: #fff;
  }
</style>
