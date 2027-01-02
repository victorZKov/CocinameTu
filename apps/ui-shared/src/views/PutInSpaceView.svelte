<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import Icon from '../components/Icon.svelte';
  import SpaceMark from '../components/SpaceMark.svelte';
  import type { RecipeCardItem, SpaceView } from '../types.js';

  interface Props {
    item: RecipeCardItem;
    /** Buzones en los que se está. */
    spaces: SpaceView[];
    busy: boolean;
    onPut: (space: SpaceView) => void;
    onBack: () => void;
  }

  let { item, spaces, busy, onPut, onBack }: Props = $props();

  let there = $derived(new Set(item.spaces?.map((mark) => mark.space_id)));
</script>

<div class="page">
  <BackHeader {onBack} />
  <h1>¿En qué buzón la pones?</h1>
  <p class="lead">{item.doc.title}. La verán todas las personas del buzón que elijas.</p>
  <ul class="rows">
    {#each spaces as space (space.space_id)}
      <li>
        {#if there.has(space.space_id)}
          <div class="row still">
            <span class="row-text">
              <span><SpaceMark name={space.name} color={space.color} /></span>
              <span>Ya está en este buzón</span>
            </span>
            <span class="row-icon"><Icon name="check" /></span>
          </div>
        {:else}
          <button type="button" class="row" aria-disabled={busy} onclick={() => onPut(space)}>
            <span class="row-text">
              <span><SpaceMark name={space.name} color={space.color} /></span>
              <strong>Ponerla aquí</strong>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        {/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  .row-text {
    gap: 0.3rem;
  }

  .still {
    cursor: auto;
  }
</style>
