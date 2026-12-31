<script lang="ts">
  interface Props {
    servings: number;
    baseServings: number;
    onChange: (nextServings: number) => void;
  }

  let { servings, baseServings, onChange }: Props = $props();
</script>

<div class="bento-card stepper-card">
  <div class="stepper-info">
    <strong>{servings} {servings === 1 ? 'Comensal' : 'Comensales'}</strong>
    <span>
      Escalado inteligente en Rust
      {#if servings !== baseServings}
        (original: {baseServings})
      {/if}
    </span>
  </div>

  <div class="stepper-controls">
    <button
      type="button"
      class="step-btn"
      aria-label="Reducir comensales"
      disabled={servings <= 1}
      onclick={() => onChange(Math.max(1, servings - 1))}
    >
      −
    </button>
    <output class="step-num" aria-live="polite">{servings}</output>
    <button
      type="button"
      class="step-btn"
      aria-label="Aumentar comensales"
      disabled={servings >= 50}
      onclick={() => onChange(Math.min(50, servings + 1))}
    >
      +
    </button>
  </div>
</div>

<style>
  .stepper-card {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
    flex-wrap: wrap;
  }

  .stepper-info {
    display: flex;
    flex-direction: column;
    gap: 0.15rem;
  }

  .stepper-info strong {
    font-family: var(--font-display);
    font-size: 1.15rem;
  }

  .stepper-info span {
    font-size: 0.84rem;
    color: var(--text-secondary);
  }

  .stepper-controls {
    display: flex;
    align-items: center;
    gap: 0.65rem;
  }

  .step-btn {
    inline-size: 48px;
    block-size: 48px;
    border-radius: var(--radius-pill);
    border: 1.5px solid var(--border-subtle);
    background: var(--bg-canvas);
    color: var(--text-primary);
    font-size: 1.35rem;
    font-weight: 800;
    cursor: pointer;
  }

  .step-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .step-num {
    min-inline-size: 2.2rem;
    text-align: center;
    font-family: var(--font-mono);
    font-size: 1.2rem;
    font-weight: 800;
  }
</style>
