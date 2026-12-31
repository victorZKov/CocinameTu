<script lang="ts">
  interface Props {
    remainingSeconds: number;
    totalSeconds: number;
    running: boolean;
    temperatureCelsius: number | null;
    onToggle: () => void;
    onAddSeconds: (deltaSeconds: number) => void;
  }

  let {
    remainingSeconds,
    totalSeconds,
    running,
    temperatureCelsius,
    onToggle,
    onAddSeconds,
  }: Props = $props();

  const RADIUS = 84;
  const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

  let formattedTime = $derived.by(() => {
    const clamped = Math.max(0, Math.floor(remainingSeconds));
    const mins = Math.floor(clamped / 60);
    const secs = clamped % 60;
    return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
  });

  let dashOffset = $derived.by(() => {
    if (totalSeconds <= 0) return 0;
    const progress = Math.max(0, Math.min(1, remainingSeconds / totalSeconds));
    return CIRCUMFERENCE * (1 - progress);
  });
</script>

<div class="timer-widget">
  <button
    type="button"
    class="ring-trigger"
    aria-label={running
      ? `Pausar temporizador (${formattedTime} restantes)`
      : `Iniciar o reanudar temporizador (${formattedTime})`}
    onclick={onToggle}
  >
    <svg width="200" height="200" viewBox="0 0 200 200" aria-hidden="true">
      <circle cx="100" cy="100" r={RADIUS} stroke="var(--color-saffron-soft)" stroke-width="14" fill="none" />
      <circle
        cx="100"
        cy="100"
        r={RADIUS}
        stroke={running ? 'var(--color-tangerine)' : 'var(--color-saffron)'}
        stroke-width="14"
        stroke-linecap="round"
        fill="none"
        stroke-dasharray={CIRCUMFERENCE}
        stroke-dashoffset={dashOffset}
        transform="rotate(-90 100 100)"
      />
    </svg>
    <span class="ring-center">
      <strong class="digits">{formattedTime}</strong>
      <span class="state-hint">
        {#if remainingSeconds <= 0}
          ¡Tiempo cumplido!
        {:else if running}
          Toca para pausar
        {:else}
          Toca para iniciar
        {/if}
      </span>
    </span>
  </button>

  <div class="quick-pills">
    <button
      type="button"
      class="btn-pill btn-neutral"
      onclick={() => onAddSeconds(60)}
    >
      +1 min
    </button>
    <button
      type="button"
      class="btn-pill btn-neutral"
      onclick={() => onAddSeconds(300)}
    >
      +5 min
    </button>
  </div>

  {#if temperatureCelsius !== null}
    <span class="badge-pill badge-tangerine thermal-badge">
      🔥 Fuego / Horno: {temperatureCelsius} °C
    </span>
  {/if}
</div>

<style>
  .timer-widget {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.9rem;
  }

  .ring-trigger {
    position: relative;
    inline-size: 200px;
    block-size: 200px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-pill);
    background: var(--bg-card);
    box-shadow: var(--shadow-bento);
    cursor: pointer;
    display: grid;
    place-items: center;
  }

  .ring-center {
    position: absolute;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.2rem;
  }

  .digits {
    font-family: var(--font-mono);
    font-size: 2.05rem;
    font-weight: 700;
    color: var(--text-primary);
    line-height: 1;
  }

  .state-hint {
    font-size: 0.78rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .quick-pills {
    display: flex;
    gap: 0.65rem;
  }

  .thermal-badge {
    font-size: 0.92rem;
    padding: 0.45rem 1rem;
  }
</style>
