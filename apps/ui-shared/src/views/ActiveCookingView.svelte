<script lang="ts">
  import GiantTimerRing from '../components/GiantTimerRing.svelte';
  import type { RecipeDocV1 } from '../types.js';

  interface Props {
    recipe: RecipeDocV1;
    onSetWakeLock: (enabled: boolean) => Promise<boolean>;
    onExit: () => void;
  }

  interface StepTimerState {
    stepNumber: number;
    totalSeconds: number;
    remainingSeconds: number;
    running: boolean;
  }

  let { recipe, onSetWakeLock, onExit }: Props = $props();

  let currentIndex = $state(0);
  let wakeLockActive = $state(false);
  let timers = $state<Record<number, StepTimerState>>({});

  // Inicializar estados de temporizador por paso que tenga timer_seconds
  $effect(() => {
    const initial: Record<number, StepTimerState> = {};
    for (const st of recipe.steps) {
      if (st.timer_seconds && st.timer_seconds > 0) {
        initial[st.step_number] = {
          stepNumber: st.step_number,
          totalSeconds: st.timer_seconds,
          remainingSeconds: st.timer_seconds,
          running: false,
        };
      }
    }
    timers = initial;
    currentIndex = 0;
  });

  // Activar WakeLock automáticamente al entrar y liberarlo al salir
  $effect(() => {
    let active = true;
    void onSetWakeLock(true).then((ok) => {
      if (active) wakeLockActive = ok;
    });
    return () => {
      active = false;
      void onSetWakeLock(false);
    };
  });

  // Reloj de 1 segundo para todos los temporizadores activos (incluidos los de pasos anteriores en segundo plano)
  $effect(() => {
    const id = setInterval(() => {
      let mutated = false;
      const next: Record<number, StepTimerState> = {};
      for (const [k, t] of Object.entries(timers)) {
        const keyNum = Number(k);
        if (t.running && t.remainingSeconds > 0) {
          mutated = true;
          const rem = Math.max(0, t.remainingSeconds - 1);
          next[keyNum] = {
            ...t,
            remainingSeconds: rem,
            running: rem > 0,
          };
        } else {
          next[keyNum] = t;
        }
      }
      if (mutated) {
        timers = next;
      }
    }, 1000);
    return () => clearInterval(id);
  });

  let totalSteps = $derived(recipe.steps.length);
  let currentStep = $derived(recipe.steps[currentIndex] ?? recipe.steps[0]);
  let progressPct = $derived(
    totalSteps > 0 ? Math.round(((currentIndex + 1) / totalSteps) * 100) : 100,
  );
  let activeTimer = $derived(
    currentStep ? (timers[currentStep.step_number] ?? null) : null,
  );
  let backgroundRunningTimers = $derived(
    Object.values(timers).filter(
      (t) => t.running && currentStep && t.stepNumber !== currentStep.step_number,
    ),
  );

  function toggleCurrentTimer(): void {
    if (!currentStep) return;
    const existing = timers[currentStep.step_number];
    if (!existing) return;
    const resetIfDone =
      existing.remainingSeconds <= 0 ? existing.totalSeconds : existing.remainingSeconds;
    timers = {
      ...timers,
      [currentStep.step_number]: {
        ...existing,
        remainingSeconds: resetIfDone,
        running: !existing.running,
      },
    };
  }

  function addSecondsToCurrentTimer(delta: number): void {
    if (!currentStep) return;
    const existing = timers[currentStep.step_number];
    if (!existing) return;
    timers = {
      ...timers,
      [currentStep.step_number]: {
        ...existing,
        totalSeconds: existing.totalSeconds + delta,
        remainingSeconds: existing.remainingSeconds + delta,
      },
    };
  }

  function formatMini(sec: number): string {
    const m = Math.floor(sec / 60);
    const s = sec % 60;
    return `${m}:${String(s).padStart(2, '0')}`;
  }
</script>

<section class="cooking-stage" aria-label="Modo Cocina Manos Sucias">
  <header class="cook-header">
    <div class="progress-meta">
      <div class="step-counter">
        <strong>Paso {currentIndex + 1} de {totalSteps}</strong>
        <span class="badge-pill badge-mint">
          {wakeLockActive ? '☀ Pantalla activa (WakeLock)' : 'Modo Cocina'}
        </span>
      </div>
      <div
        class="progress-track"
        role="progressbar"
        aria-label="Progreso de la receta"
        aria-valuemin={1}
        aria-valuemax={totalSteps}
        aria-valuenow={currentIndex + 1}
      >
        <div class="progress-fill" style="transform: scaleX({progressPct / 100});"></div>
      </div>
    </div>

    <button type="button" class="btn-pill btn-neutral exit-btn" onclick={onExit}>
      Salir
    </button>
  </header>

  {#if backgroundRunningTimers.length > 0}
    <div class="bg-timers-bar" aria-live="polite">
      {#each backgroundRunningTimers as bg (bg.stepNumber)}
        <button
          type="button"
          class="badge-pill badge-saffron bg-timer-pill"
          onclick={() => {
            const idx = recipe.steps.findIndex((s) => s.step_number === bg.stepNumber);
            if (idx >= 0) currentIndex = idx;
          }}
        >
          ⏱ Paso {bg.stepNumber}: {formatMini(bg.remainingSeconds)}
        </button>
      {/each}
    </div>
  {/if}

  {#if currentStep}
    <div class="instruction-card bento-card">
      <span class="recipe-mini-title">{recipe.title}</span>
      <p class="high-vis-instruction">{currentStep.instruction}</p>

      {#if activeTimer}
        <GiantTimerRing
          remainingSeconds={activeTimer.remainingSeconds}
          totalSeconds={activeTimer.totalSeconds}
          running={activeTimer.running}
          temperatureCelsius={currentStep.temperature_celsius}
          onToggle={toggleCurrentTimer}
          onAddSeconds={addSecondsToCurrentTimer}
        />
      {:else if currentStep.temperature_celsius !== null}
        <span class="badge-pill badge-tangerine thermal-solo">
          🔥 Fuego / Horno: {currentStep.temperature_celsius} °C
        </span>
      {/if}
    </div>
  {/if}

  <footer class="asymmetric-controls">
    <button
      type="button"
      class="btn-pill btn-neutral prev-btn"
      disabled={currentIndex <= 0}
      onclick={() => {
        if (currentIndex > 0) currentIndex -= 1;
      }}
    >
      ← Anterior
    </button>

    {#if currentIndex + 1 < totalSteps}
      <button
        type="button"
        class="btn-pill btn-primary-tangerine next-btn"
        onclick={() => {
          currentIndex += 1;
        }}
      >
        ¡Siguiente Paso! →
      </button>
    {:else}
      <button
        type="button"
        class="btn-pill btn-primary-tangerine next-btn"
        onclick={onExit}
      >
        ¡Plato Terminado! ✓
      </button>
    {/if}
  </footer>
</section>

<style>
  .cooking-stage {
    min-block-size: calc(100dvh - 3rem);
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 1.25rem;
    padding-block: 0.5rem 1rem;
  }

  .cook-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1.25rem;
  }

  .progress-meta {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .step-counter {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.6rem;
    font-size: 1rem;
  }

  .progress-track {
    block-size: 10px;
    border-radius: var(--radius-pill);
    background: var(--border-subtle);
    overflow: hidden;
  }

  .progress-fill {
    block-size: 100%;
    inline-size: 100%;
    background: var(--color-tangerine);
    transform-origin: left center;
    transition: transform 220ms ease;
  }

  .exit-btn {
    flex: none;
    margin-inline-start: 0.75rem;
  }

  .bg-timers-bar {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .bg-timer-pill {
    border: 1px solid var(--color-saffron);
    cursor: pointer;
    font-family: var(--font-mono);
  }

  .instruction-card {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    gap: 1.5rem;
    padding: clamp(1.4rem, 4vw, 2.5rem);
  }

  .recipe-mini-title {
    font-size: 0.88rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .high-vis-instruction {
    font-size: clamp(1.5rem, 3.2vw, 1.75rem);
    line-height: 1.35;
    font-weight: 700;
    color: var(--text-primary);
    max-inline-size: 46ch;
  }

  .thermal-solo {
    font-size: 1rem;
    padding: 0.5rem 1.1rem;
  }

  /* Botonera Inferior Asimétrica Anti-Errores (35% / 65%, altura 60px) */
  .asymmetric-controls {
    display: grid;
    grid-template-columns: 35fr 65fr;
    gap: 0.85rem;
  }

  .prev-btn,
  .next-btn {
    min-block-size: 60px;
    font-size: 1.05rem;
  }

  .prev-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
</style>
