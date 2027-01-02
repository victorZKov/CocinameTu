<script lang="ts">
  import Icon from './Icon.svelte';

  interface Props {
    value: number;
    onChange: (next: number) => void;
  }

  let { value, onChange }: Props = $props();
</script>

<div class="stepper">
  <button
    type="button"
    aria-label="Una persona menos"
    aria-disabled={value <= 1}
    onclick={() => value > 1 && onChange(value - 1)}
  >
    <Icon name="minus" />
  </button>
  <output aria-live="polite">{value} {value === 1 ? 'persona' : 'personas'}</output>
  <button
    type="button"
    aria-label="Una persona más"
    aria-disabled={value >= 50}
    onclick={() => value < 50 && onChange(value + 1)}
  >
    <Icon name="plus" />
  </button>
</div>

<style>
  .stepper {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.6rem;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--bg-card);
  }

  output {
    font-size: 1.15rem;
    font-weight: 800;
  }

  button {
    display: grid;
    place-items: center;
    inline-size: 3.2rem;
    block-size: 3.2rem;
    border: 0;
    border-radius: 50%;
    background: var(--color-tangerine-soft);
    color: var(--color-action);
    cursor: pointer;
  }

  button[aria-disabled='true'] {
    opacity: 0.4;
  }
</style>
