<script lang="ts">
  import type { RecipeCardItem } from '../types.js';
  import CategoryIllustration from './CategoryIllustration.svelte';
  import Icon from './Icon.svelte';

  let { item, onOpen }: { item: RecipeCardItem; onOpen: () => void } = $props();
</script>

<button type="button" class="row" onclick={onOpen}>
  <span class="thumb">
    {#if item.cover_data_url}
      <img src={item.cover_data_url} alt="" loading="lazy" />
    {:else}
      <CategoryIllustration category={item.doc.category} size={46} />
    {/if}
  </span>
  <span class="row-text">
    <strong>{item.doc.title}</strong>
    {#if item.total_minutes > 0 || item.shared_by}
      <small>
        {[
          item.total_minutes > 0 ? `${item.total_minutes} minutos` : '',
          item.shared_by ? `De ${item.shared_by}` : '',
        ]
          .filter(Boolean)
          .join(' · ')}
      </small>
    {/if}
  </span>
  <span class="row-arrow"><Icon name="arrow" size={22} /></span>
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
  }
</style>
