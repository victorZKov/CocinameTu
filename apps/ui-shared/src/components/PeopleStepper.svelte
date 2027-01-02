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
    container-type: inline-size;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.6rem;
    border: 1px solid var(--border-subtle);
    /* Con radio de píldora, al pasar a dos filas quedaría un círculo. */
    border-radius: 44px;
    background: var(--bg-card);
  }

  output {
    text-align: center;
    font-size: 1.15rem;
    font-weight: 800;
  }

  /* Con la letra muy grande, el número ocupa su propia línea para no partir la palabra. */
  @container (max-width: 14em) {
    output {
      order: -1;
      flex-basis: 100%;
    }
  }

  button {
    display: grid;
    flex: none;
    place-items: center;
    inline-size: min(3.2rem, 72px);
    block-size: min(3.2rem, 72px);
    border: 0;
    border-radius: 50%;
    background: var(--color-tangerine-soft);
    color: var(--color-action);
    cursor: pointer;
  }

  button[aria-disabled='true'] {
    opacity: 0.4;
    cursor: default;
  }
</style>
