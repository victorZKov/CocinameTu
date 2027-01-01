<script lang="ts">
  import Icon from './Icon.svelte';

  let { onBack, label = 'Volver' }: { onBack: () => void; label?: string } = $props();
</script>

<button type="button" class="back" onclick={onBack}>
  <Icon name="back" size={24} />
  {label}
</button>

<style>
  .back {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    border: 0;
    background: none;
    padding: 0 0.8rem 0 0;
    font-weight: 700;
    color: var(--text-primary);
    cursor: pointer;
  }
</style>
