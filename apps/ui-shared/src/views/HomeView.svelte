<script lang="ts">
  import CategoryIllustration from '../components/CategoryIllustration.svelte';
  import Icon, { type IconName } from '../components/Icon.svelte';
  import { readSenderName } from '../senderName.js';
  import RecipeRow from '../components/RecipeRow.svelte';
  import type { AddWay, RecipeCardItem } from '../types.js';

  interface Props {
    recipes: RecipeCardItem[];
    ways: AddWay[];
    onAdd: (way?: AddWay) => void;
    onReceive: () => void;
    onOpen: (id: string) => void;
    onSeeAll: () => void;
    /** Ausente donde no hay avisos. */
    onNotices?: () => void;
    /** Avisos sin ver. */
    unseen?: number;
  }

  let { recipes, ways, onAdd, onReceive, onOpen, onSeeAll, onNotices, unseen = 0 }: Props = $props();

  const wayButton: Record<AddWay, { label: string; icon: IconName }> = {
    speak: { label: 'Dictarla', icon: 'mic' },
    photo: { label: 'Con una foto', icon: 'camera' },
    write: { label: 'Escribirla', icon: 'write' },
    web: { label: 'De internet', icon: 'web' },
    paste: { label: 'Pegar texto', icon: 'paste' },
  };

  const name = readSenderName();

  // Una receta distinta cada día, siempre la misma durante ese día.
  const today = Math.floor(Date.now() / 86_400_000);
  let idea = $derived(recipes.length > 0 ? (recipes[today % recipes.length] ?? null) : null);
</script>

<div class="page">
  {#if onNotices}
    <button type="button" class="btn-pill btn-neutral bell" onclick={onNotices}>
      <Icon name="bell" size={24} />
      Avisos
      {#if unseen > 0}
        <span class="unseen">{unseen}</span>{' '}<span class="visually-hidden">sin ver</span>
      {/if}
    </button>
  {/if}
  {#if idea}
    <h1>¿Qué cocinamos hoy{name ? `, ${name}` : ''}?</h1>
    <section class="hero" aria-labelledby="idea-title">
      <div class="hero-picture">
        {#if idea.cover_data_url}
          <img src={idea.cover_data_url} alt="" />
        {:else}
          <CategoryIllustration category={idea.doc.category} size={104} />
        {/if}
      </div>
      <div class="hero-text">
        <h2 id="idea-title">{idea.doc.title}</h2>
        {#if idea.total_minutes > 0}<p>Se hace en {idea.total_minutes} minutos</p>{/if}
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          onclick={() => idea && onOpen(idea.doc.id)}
        >
          Ver la receta
        </button>
      </div>
    </section>
  {:else}
    <h1>Guarda tu primera receta</h1>
    <section class="hero">
      <div class="hero-text">
        <p>{ways.includes('speak')
            ? 'Puedes contarla en voz alta, hacerle una foto o escribirla.'
            : 'Puedes copiarla de una libreta o escribirla.'} La tendrás siempre a mano para cocinar.</p>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          onclick={() => onAdd()}
        >
          Añadir una receta
        </button>
      </div>
    </section>
  {/if}

  <section class="block" aria-labelledby="add-title">
    <h2 id="add-title">Añadir una receta</h2>
    <div class="rounds">
      {#each ways as way (way)}
        <button type="button" class="round" onclick={() => onAdd(way)}>
          <span><Icon name={wayButton[way].icon} size={28} /></span>
          {wayButton[way].label}
        </button>
      {/each}
      <button type="button" class="round" onclick={onReceive}>
        <span><Icon name="inbox" size={28} /></span>
        Me la han enviado
      </button>
    </div>
  </section>

  {#if recipes.length > 0}
    <section class="block" aria-labelledby="mine-title">
      <h2 id="mine-title">Tus recetas</h2>
      <ul class="rows">
        {#each recipes.slice(0, 4) as item (item.doc.id)}
          <li><RecipeRow {item} onOpen={() => onOpen(item.doc.id)} /></li>
        {/each}
      </ul>
      {#if recipes.length > 4}
        <button type="button" class="btn-pill btn-neutral wide" onclick={onSeeAll}>
          Ver las {recipes.length} recetas
        </button>
      {/if}
    </section>
  {/if}
</div>

<style>
  .bell {
    align-self: flex-end;
    max-inline-size: 100%;
  }

  .unseen {
    min-inline-size: 1.7em;
    padding-inline: 0.4em;
    border-radius: var(--radius-pill);
    background: var(--color-action);
    color: #fff;
    line-height: 1.7;
    text-align: center;
  }

  .hero {
    overflow: hidden;
    border-radius: var(--radius-bento);
    background: var(--color-tangerine-soft);
    border: 1px solid rgba(255, 107, 53, 0.24);
  }

  .hero-picture {
    display: grid;
    place-items: center;
    block-size: 9.5rem;
    background: #ffe3d3;
  }

  .hero-picture img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .hero-text {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    padding: 1.1rem 1.2rem 1.2rem;
  }

  .hero-text h2 {
    font-size: 1.4rem;
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
  }
</style>
