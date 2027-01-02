<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { prepareAlarm, startAlarm, stopAlarm } from '../alarm.js';
  import Icon from '../components/Icon.svelte';
  import type { RecipeDocV1 } from '../types.js';

  interface Props {
    recipe: RecipeDocV1;
    /** Ingredientes con las cantidades ya ajustadas a las personas elegidas. */
    ingredients?: string[];
    onSetWakeLock: (enabled: boolean) => Promise<boolean>;
    onMarkCooked?: () => Promise<void> | void;
    onExit: () => void;
  }

  interface Clock {
    total: number;
    /** Momento en que termina, en milisegundos; `null` si está parado. */
    endsAt: number | null;
    left: number;
  }

  let { recipe, ingredients, onSetWakeLock, onMarkCooked, onExit }: Props = $props();

  // -1: lo que hace falta tener a mano. Después, los pasos. Al final, la despedida.
  let index = $state(-1);
  let clocks = $state<Record<number, Clock>>({});
  // Pasos cuyo tiempo ha terminado y que la persona aún no ha dado por vistos. El sonido para
  // solo; el aviso se queda.
  let expired = $state<number[]>([]);
  let sounding = $state(false);
  let cookedBusy = $state(false);
  let cookedMarked = $state(false);
  /** Encabezado de la pantalla que se ve: recibe el foco al entrar y al cambiar de paso. */
  let heading = $state<HTMLElement>();
  /** Lo que lee el lector de pantalla al cambiar de paso o añadir un minuto. */
  let announcement = $state('');
  let footer = $state<HTMLElement>();
  /** El pie se queda fijo abajo mientras deje sitio al paso. */
  let docked = $state(true);

  let lines = $derived(ingredients ?? recipe.ingredients.map((entry) => entry.display_text));
  let step = $derived(recipe.steps[index] ?? null);
  let finished = $derived(index >= recipe.steps.length);
  let clock = $derived(step ? (clocks[step.step_number] ?? null) : null);
  let others = $derived(
    Object.entries(clocks)
      .map(([number, value]) => ({ number: Number(number), ...value }))
      .filter((entry) => entry.endsAt !== null && entry.number !== step?.step_number),
  );

  let expiredSteps = $derived(
    expired.length === 1
      ? `del paso ${expired[0]}`
      : `de los pasos ${expired.slice(0, -1).join(', ')} y ${expired.at(-1)}`,
  );

  $effect(() => {
    const initial: Record<number, Clock> = {};
    for (const entry of recipe.steps) {
      if (entry.timer_seconds && entry.timer_seconds > 0) {
        initial[entry.step_number] = {
          total: entry.timer_seconds,
          endsAt: null,
          left: entry.timer_seconds,
        };
      }
    }
    clocks = initial;
    index = -1;
    cookedMarked = false;
    expired = [];
  });

  // Con la letra muy grande el pie llega a ocupar casi toda la pantalla. El alto cambia con la
  // letra y con el número de botones: se mide.
  $effect(() => {
    const element = footer;
    if (!element) return;
    const root = document.documentElement.style;
    const measure = (): void => {
      const height = element.offsetHeight;
      docked = height <= window.innerHeight * 0.45;
      // Para que lo que recibe el foco no quede debajo del pie.
      root.scrollPaddingBottom = docked ? `${height}px` : '0px';
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element, { box: 'border-box' });
    window.addEventListener('resize', measure);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', measure);
      root.removeProperty('scroll-padding-bottom');
    };
  });

  $effect(() => {
    void onSetWakeLock(true);
    return () => {
      stopAlarm();
      void onSetWakeLock(false);
    };
  });

  function syncClocks(): void {
    const now = Date.now();
    for (const [key, value] of Object.entries(clocks)) {
      if (value.endsAt === null) continue;
      const left = Math.max(0, Math.ceil((value.endsAt - now) / 1000));
      if (left !== value.left) value.left = left;
      if (left === 0) {
        value.endsAt = null;
        const number = Number(key);
        if (!expired.includes(number)) expired = [...expired, number].sort((a, b) => a - b);
        sounding = true;
        startAlarm(() => (sounding = false));
      }
    }
  }

  // Se calcula con la hora de fin y no restando segundos: así no se atrasa si el móvil se duerme.
  $effect(() => {
    const id = setInterval(syncClocks, 250);
    const onVisibility = (): void => {
      if (!document.hidden) syncClocks();
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      clearInterval(id);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  });

  function toggleClock(): void {
    if (!clock) return;
    if (clock.endsAt !== null) {
      clock.left = Math.max(0, Math.ceil((clock.endsAt - Date.now()) / 1000));
      clock.endsAt = null;
      return;
    }
    prepareAlarm();
    const number = step?.step_number;
    if (number !== undefined && expired.includes(number)) {
      expired = expired.filter((entry) => entry !== number);
      if (expired.length === 0) stopAlarm();
    }
    if (clock.left <= 0) clock.left = clock.total;
    clock.endsAt = Date.now() + clock.left * 1000;
  }

  function addMinute(): void {
    if (!clock) return;
    clock.left += 60;
    if (clock.endsAt !== null) {
      prepareAlarm();
      clock.endsAt += 60_000;
    }
    announcement = `Quedan ${spokenTime(clock.left)}`;
  }

  function closeAlarm(): void {
    stopAlarm();
    expired = [];
    // El botón desaparece con el aviso.
    void focusHeading();
  }

  function show(seconds: number): string {
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    const rest = String(seconds % 60).padStart(2, '0');
    return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${rest}` : `${minutes}:${rest}`;
  }

  async function focusHeading(): Promise<void> {
    await tick();
    heading?.focus({ preventScroll: true });
  }

  // El botón que abrió este modo ya no está: sin esto el foco queda en el documento.
  onMount(() => void focusHeading());

  function spokenStep(): string {
    if (!step) return '';
    const heat =
      step.temperature_celsius !== null ? ` A ${step.temperature_celsius} grados.` : '';
    return `Paso ${index + 1} de ${recipe.steps.length}. ${step.instruction}${heat}`;
  }

  function spokenTime(seconds: number): string {
    const minutes = Math.floor(seconds / 60);
    const rest = seconds % 60;
    const parts = [];
    if (minutes > 0) parts.push(`${minutes} ${minutes === 1 ? 'minuto' : 'minutos'}`);
    if (rest > 0) parts.push(`${rest} ${rest === 1 ? 'segundo' : 'segundos'}`);
    return parts.join(' y ');
  }

  function goTo(next: number): void {
    index = next;
    window.scrollTo(0, 0);
    announcement = spokenStep();
    void focusHeading();
  }

  async function finishAndMarkCooked(): Promise<void> {
    if (cookedBusy) return;
    cookedBusy = true;
    try {
      if (onMarkCooked && !cookedMarked) {
        await onMarkCooked();
        cookedMarked = true;
      }
      onExit();
    } finally {
      cookedBusy = false;
    }
  }
</script>

<section class="cook" aria-label="Cocinar paso a paso">
  <header>
    {#if step}
      <h1 class="where" tabindex="-1" bind:this={heading}>Paso {index + 1} de {recipe.steps.length}</h1>
    {:else}
      <strong class="where">{recipe.title}</strong>
    {/if}
    <button type="button" class="btn-pill btn-neutral" onclick={onExit}>Salir</button>
  </header>

  <div class={expired.length > 0 ? 'ringing' : 'visually-hidden'}>
    <strong role="alert">
      {#if expired.length > 0}¡Ya ha pasado el tiempo {expiredSteps}!{/if}
    </strong>
    {#if expired.length > 0}
      <button type="button" class="btn-pill btn-neutral main-action" onclick={closeAlarm}>
        {sounding ? 'Parar el sonido' : 'Entendido'}
      </button>
    {/if}
  </div>

  {#each others as other (other.number)}
    <button
      type="button"
      class="btn-pill btn-neutral wide"
      onclick={() => {
        const at = recipe.steps.findIndex((entry) => entry.step_number === other.number);
        if (at >= 0) goTo(at);
      }}
    >
      Paso {other.number}: quedan {show(other.left)}
    </button>
  {/each}

  <p class="visually-hidden" role="status">{announcement}</p>

  <div class="body">
    {#if finished}
      <span class="done"><Icon name="check" size={56} /></span>
      <h1 tabindex="-1" bind:this={heading}>¡Ya está! Que aproveche.</h1>
    {:else if step}
      <p class="instruction">{step.instruction}</p>
      {#if step.temperature_celsius !== null}
        <p class="heat">A {step.temperature_celsius} grados</p>
      {/if}
      {#if clock}
        <div class="clock">
          <span class={['time', { hours: clock.left >= 3600 }]} role="timer">{show(clock.left)}</span>
          <button type="button" class="btn-pill btn-neutral main-action" onclick={toggleClock}>
            {clock.endsAt !== null ? 'Parar el reloj' : 'Poner el reloj'}
          </button>
          <button type="button" class="btn-pill btn-plain wide" onclick={addMinute}>
            Añadir un minuto
          </button>
        </div>
      {/if}
    {:else}
      <h1 tabindex="-1" bind:this={heading}>Ten a mano</h1>
      <ul>
        {#each lines as line, i (i)}<li>{line}</li>{/each}
      </ul>
    {/if}
  </div>

  <footer bind:this={footer} class={{ docked }}>
    <p class="visually-hidden" role="status">{cookedBusy ? 'Apuntando…' : ''}</p>
    {#if finished}
      {#if onMarkCooked && !cookedMarked}
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          aria-disabled={cookedBusy}
          onclick={() => void finishAndMarkCooked()}
        >
          {cookedBusy ? 'Apuntando…' : '¡Hecho! Apuntar que la cociné'}
        </button>
        <button type="button" class="btn-pill btn-plain wide" onclick={onExit}>
          Salir sin apuntar
        </button>
      {:else}
        <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onExit}>
          Terminar
        </button>
      {/if}
    {:else}
      <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={() => goTo(index + 1)}>
        {#if index < 0}
          Empezar
        {:else if index + 1 === recipe.steps.length}
          He terminado
        {:else}
          Siguiente paso
        {/if}
      </button>
    {/if}
    {#if index >= 0}
      <button type="button" class="btn-pill btn-plain wide" onclick={() => goTo(index - 1)}>
        Volver al anterior
      </button>
    {/if}
  </footer>
</section>

<style>
  .cook {
    display: flex;
    flex-direction: column;
    gap: 1rem;
    min-block-size: calc(100dvh - 2.5rem);
    max-inline-size: 760px;
    margin-inline: auto;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 1rem;
    font-size: 1.1rem;
  }

  header button {
    flex: none;
    /* Solo en pantallas estrechas tiene menos relleno, para dejar sitio al nombre. */
    padding-inline: clamp(12px, calc(100vw - 367px), min(1.25rem, 28px));
  }

  /* El encabezado del paso tiene el mismo aspecto que el nombre de la receta. Si no cabe junto a
     «Salir», el botón baja. */
  .where {
    flex: 1 1 6em;
    min-inline-size: 0;
    font: inherit;
    font-weight: 700;
    letter-spacing: normal;
  }

  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 1.3rem;
  }

  .instruction {
    font-size: clamp(1.55rem, 6.500vw, 2.1rem);
    line-height: 1.35;
    font-weight: 700;
  }

  .heat {
    font-size: 1.25rem;
    font-weight: 700;
    color: var(--color-tangerine-ink);
  }

  .clock {
    container-type: inline-size;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    padding: 1.1rem;
    border-radius: var(--radius-bento);
    background: var(--color-saffron-soft);
    text-align: center;
  }

  .time {
    font-size: min(3.4rem, 32cqi);
    white-space: nowrap;
    font-weight: 800;
    font-variant-numeric: tabular-nums;
    line-height: 1.1;
  }

  .time.hours {
    font-size: min(3.4rem, 21cqi);
  }

  .ringing {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
    padding: 1.1rem;
    border-radius: var(--radius-md);
    background: var(--color-action);
    color: #fff;
    font-size: 1.2rem;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 1.25rem;
  }

  li {
    padding-block: 0.6rem;
    border-block-end: 1px solid var(--border-subtle);
  }

  .done {
    align-self: center;
    color: var(--color-mint-ink);
  }

  .done + h1 {
    text-align: center;
  }

  footer.docked {
    position: sticky;
    inset-block-end: 0;
  }

  footer {
    padding-block: 0.6rem calc(0.4rem + env(safe-area-inset-bottom, 0px));
    background: var(--bg-canvas);
  }
</style>
