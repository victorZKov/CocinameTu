<script lang="ts">
  import type { RecipeSpaceMark } from '../types.js';
  import SpaceMark from './SpaceMark.svelte';

  let { marks }: { marks: RecipeSpaceMark[] } = $props();
</script>

<span class="marks">
  {#each marks as mark (mark.space_id)}
    <SpaceMark name={mark.name} color={mark.color} />
  {/each}
</span>

<style>
  .marks {
    display: flex;
    flex-wrap: wrap;
    gap: 0.35rem;
    margin-block-start: 0.2rem;
  }
</style>
