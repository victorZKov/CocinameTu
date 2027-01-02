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
</style>
