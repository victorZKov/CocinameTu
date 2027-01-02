<script lang="ts">
  import { whoPutIt } from '../spaceWords.js';
  import type { RecipeCardItem } from '../types.js';
  import CategoryIllustration from './CategoryIllustration.svelte';
  import Icon from './Icon.svelte';
  import SpaceMarks from './SpaceMarks.svelte';

  interface Props {
    item: RecipeCardItem;
    onOpen: () => void;
    /** Qué hace la fila, si no es abrir la receta. */
    action?: string;
  }

  let { item, onOpen, action }: Props = $props();

  let marks = $derived(item.spaces ?? []);
  let about = $derived(
    [
      item.total_minutes > 0 ? `${item.total_minutes} minutos` : '',
      whoPutIt(marks) || (item.shared_by ? `De ${item.shared_by}` : ''),
    ]
      .filter(Boolean)
      .join(' · '),
  );
</script>

<button type="button" class={['row', { doing: action }]} onclick={onOpen}>
  <span class="thumb">
    {#if item.cover_data_url}
      <img src={item.cover_data_url} alt="" loading="lazy" />
    {:else}
      <CategoryIllustration category={item.doc.category} size={46} />
    {/if}
  </span>
  <span class="row-text">
    <strong>{item.doc.title}</strong>
    {#if about}<small>{about}</small>{/if}
    {#if marks.length > 0}<SpaceMarks {marks} />{/if}
  </span>
  {#if action}
    <span class="action">{action}</span>
  {:else}
    <span class="row-arrow"><Icon name="arrow" size={22} /></span>
  {/if}
</button>

<style>
  /* La consulta se hace sobre el elemento de la lista: un botón no sirve de contenedor. */
  :global(.rows > li:has(.thumb)) {
    container-type: inline-size;
  }

  .thumb {
    flex: none;
    display: grid;
    place-items: center;
    inline-size: min(3.4rem, 76px);
    block-size: min(3.4rem, 76px);
    border-radius: 14px;
    overflow: hidden;
    background: var(--color-saffron-soft);
  }

  .action {
    flex: none;
    color: var(--color-action);
    font-weight: 700;
  }

  .thumb img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  /* Después de `.thumb`, para que gane. Con la letra muy grande, la miniatura deja el sitio al nombre. */
  @container (max-width: 10em) {
    .thumb {
      display: none;
    }

    .doing {
      flex-wrap: wrap;
    }

    .doing .row-text {
      flex-basis: 100%;
    }
  }
</style>
