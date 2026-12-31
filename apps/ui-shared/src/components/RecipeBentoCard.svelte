<script lang="ts">
  import type { DishCategory, RecipeCardItem } from '../types.js';
  import CategoryIllustration from './CategoryIllustration.svelte';

  interface Props {
    item: RecipeCardItem;
    onOpen: (item: RecipeCardItem) => void;
  }

  let { item, onOpen }: Props = $props();

  const pastelByCategory: Record<DishCategory, string> = {
    starter: 'bento-mint',
    soup: 'bento-tangerine',
    main: 'bento-saffron',
    dessert: 'bento-berry',
    sauce: 'bento-mint',
    drink: 'bento-berry',
  };

  const categoryName: Record<DishCategory, string> = {
    starter: 'Entrante',
    soup: 'De cuchara',
    main: 'Principal',
    dessert: 'Postre',
    sauce: 'Salsa',
    drink: 'Bebida',
  };

  let pastelClass = $derived(pastelByCategory[item.doc.category]);
</script>

<button
  type="button"
  class="recipe-card bento-card"
  onclick={() => onOpen(item)}
>
  <div class="card-visual {item.cover_data_url ? 'has-photo' : pastelClass}">
    {#if item.cover_data_url}
      <img src={item.cover_data_url} alt={item.doc.title} loading="lazy" />
    {:else}
      <CategoryIllustration category={item.doc.category} size={58} />
    {/if}
    <span class="floating-time">{item.total_minutes} min</span>
  </div>

  <div class="card-body">
    <div class="meta-line">
      <span class="cat-tag">{categoryName[item.doc.category]}</span>
      <span>{item.doc.servings_base} raciones</span>
    </div>

    <h3 class="card-title">{item.doc.title}</h3>

    {#if item.doc.author_note}
      <p class="family-hint">✦ {item.doc.author_note}</p>
    {/if}
  </div>
</button>

<style>
  .recipe-card {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    text-align: left;
    padding: 0.75rem;
    gap: 0.75rem;
    cursor: pointer;
    inline-size: 100%;
  }

  .recipe-card:hover {
    transform: translateY(-2px);
  }

  .card-visual {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    aspect-ratio: 16 / 10;
    border-radius: var(--radius-md);
    overflow: hidden;
  }

  .card-visual img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .floating-time {
    position: absolute;
    inset-block-end: 0.55rem;
    inset-inline-end: 0.55rem;
    background: rgba(255, 253, 249, 0.94);
    color: var(--text-primary);
    border-radius: var(--radius-pill);
    padding: 0.2rem 0.6rem;
    font-family: var(--font-mono);
    font-size: 0.75rem;
    font-weight: 700;
  }

  .card-body {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    padding-inline: 0.25rem;
  }

  .meta-line {
    display: flex;
    justify-content: space-between;
    font-size: 0.78rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .cat-tag {
    color: var(--color-tangerine-ink);
  }

  .card-title {
    font-size: 1.06rem;
  }

  .family-hint {
    font-size: 0.82rem;
    color: var(--color-saffron-ink);
    background: var(--color-saffron-soft);
    border-radius: var(--radius-sm);
    padding: 0.35rem 0.55rem;
  }
</style>
