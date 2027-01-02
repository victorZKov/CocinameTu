<script lang="ts" module>
  /** Solo se escucha una casilla a la vez: al empezar otra, la anterior se cierra. */
  let closeActive: (() => void) | null = null;
</script>

<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { Dictation, DictationSection, DictationSession } from '../types.js';
  import { userMessage } from '../userMessage.js';
  import Icon from './Icon.svelte';

  interface Props {
    voice: Dictation;
    section: DictationSection;
    /** Lo que hay ahora en la casilla. */
    value: string;
    onChange: (next: string) => void;
    /** Se ha dicho para cuántas personas es. */
    onServings?: (servings: number) => void;
    /** Trozo terminado, tal como se ha dicho. */
    onHeard?: (text: string, confidence: number | null) => void;
    /** `true` mientras escucha o escribe lo dicho. */
    busy?: boolean;
    /** Botón redondo grande, para el dictado guiado. */
    big?: boolean;
    label?: string;
  }

  let {
    voice,
    section,
    value,
    onChange,
    onServings,
    onHeard,
    busy = $bindable(false),
    big = false,
    label = 'Dictar',
  }: Props = $props();

  type Phase = 'idle' | 'starting' | 'listening' | 'paused' | 'closing' | 'download' | 'downloading';

  let phase = $state<Phase>('idle');
  let done = $state<string[]>([]);
  let partial = $state('');
  let level = $state(0);
  let error = $state('');
  let previous = $state<string | null>(null);
  let added = $state(false);
  let silent = $state(false);
  let session: DictationSession | null = null;
  let turn = 0;
  let root = $state<HTMLDivElement>();
  let panel = $state<HTMLDivElement>();
  let mainButton = $state<HTMLButtonElement>();
  let micButton = $state<HTMLButtonElement>();
  let focusWasInside = false;
  let lastPhase: Phase = 'idle';

  // El botón grande solo ofrece deshacer en el nombre, que es lo único que sustituye, y cuando
  // hay un nombre anterior al que volver.
  let canUndo = $derived(
    previous !== null && (!big || (section === 'title' && previous !== '' && value !== '')),
  );
  let heard = $derived([...done, partial].filter(Boolean).join(' '));
  let open = $derived(phase !== 'idle' && phase !== 'download' && phase !== 'downloading');

  let pauseText = $derived(
    silent ? 'He dejado de escuchar porque había silencio. Pulsa Seguir hablando.' : 'En pausa',
  );

  // Lo que anuncia el lector de pantalla. Los parciales no entran.
  let announcement = $derived.by(() => {
    switch (phase) {
      case 'download':
        return 'Para dictar hay que descargar el español.';
      case 'downloading':
        return 'Descargando… puede tardar';
      case 'listening':
        return 'Te escucho…';
      case 'paused':
        return pauseText;
      case 'closing':
        return 'Escribiendo lo que has dicho…';
      case 'idle':
        return added ? 'Texto añadido' : '';
      default:
        return '';
    }
  });

  $effect(() => {
    busy = open;
  });

  $effect(() => () => untrack(drop));

  // Antes de que cambie la pantalla, porque el botón enfocado puede desaparecer.
  $effect.pre(() => {
    void phase;
    focusWasInside = !!root?.contains(document.activeElement);
  });

  $effect(() => {
    const next = phase;
    untrack(() => {
      const opening = lastPhase === 'idle' && next !== 'idle';
      lastPhase = next;
      // Safari no enfoca el botón que se toca: al abrir, el foco puede estar en la página.
      const lost = document.activeElement === document.body;
      if (focusWasInside || (opening && lost)) void placeFocus();
    });
  });

  async function placeFocus(): Promise<void> {
    await tick();
    if (phase === 'idle') micButton?.focus();
    else if (mainButton) mainButton.focus();
    else panel?.focus();
  }

  /** Al salir de la pantalla se deja de escuchar. */
  function drop(): void {
    turn += 1;
    void session?.cancel().catch(() => undefined);
    session = null;
    if (closeActive === finish) closeActive = null;
  }

  async function start(): Promise<void> {
    if (phase !== 'idle' && phase !== 'download') return;
    closeActive?.();
    closeActive = finish;
    const mine = ++turn;
    phase = 'starting';
    error = '';
    previous = null;
    added = false;
    done = [];
    partial = '';
    try {
      const availability = await voice.status();
      if (mine !== turn) return;
      if (availability === 'model_download_required') {
        phase = 'download';
        return;
      }
      const opened = await voice.listen({
        onPartial: (text) => {
          if (mine === turn) partial = text;
        },
        onFinal: (text, confidence) => {
          if (mine !== turn) return;
          partial = '';
          done = [...done, text];
          onHeard?.(text, confidence);
        },
        onLevel: (next) => {
          if (mine === turn) level = next;
        },
        onState: (state, reason) => {
          if (mine !== turn) return;
          if (state === 'stopped') void write(mine);
          else {
            silent = reason === 'silence';
            phase = state;
          }
        },
        onError: (message) => {
          if (mine === turn) error = message;
        },
      });
      if (mine !== turn) {
        void opened.cancel().catch(() => undefined);
        return;
      }
      session = opened;
      if (phase === 'starting') phase = 'listening';
    } catch (err) {
      if (mine !== turn) return;
      error ||= userMessage(err, 'No he podido escucharte. Prueba otra vez.');
      phase = 'idle';
    }
  }

  async function resume(): Promise<void> {
    error = '';
    try {
      await session?.resume();
    } catch (err) {
      error ||= userMessage(err, 'No he podido escucharte. Prueba otra vez.');
    }
  }

  function finish(): void {
    if (phase !== 'listening' && phase !== 'paused') return;
    const mine = turn;
    phase = 'closing';
    void session?.stop().catch(() => undefined);
    // El aviso de que ha terminado llega después del último trozo. Si no llega, se escribe lo que haya.
    setTimeout(() => void write(mine), 4000);
  }

  async function write(mine: number): Promise<void> {
    if (mine !== turn) return;
    turn += 1;
    session = null;
    if (closeActive === finish) closeActive = null;
    if (partial) onHeard?.(partial, null);
    const said = heard;
    partial = '';
    if (!said) {
      phase = 'idle';
      error ||= 'No te hemos oído. Acerca el móvil y prueba otra vez.';
      return;
    }
    phase = 'closing';
    try {
      const tidy = await voice.tidy(section, said);
      if (tidy.text) {
        const before = value.trimEnd();
        previous = value;
        added = true;
        // El nombre se cambia entero; en lo demás se añade a lo que ya había.
        onChange(section === 'title' || !before ? tidy.text : `${before}\n${tidy.text}`);
      }
      if (tidy.servings) onServings?.(tidy.servings);
    } catch (err) {
      error = userMessage(err, 'No hemos podido escribir lo que has dicho. Prueba otra vez.');
    } finally {
      phase = 'idle';
      done = [];
    }
  }

  async function download(): Promise<void> {
    if (phase !== 'download') return;
    phase = 'downloading';
    error = '';
    try {
      const availability = await voice.prepare();
      phase = 'idle';
      if (availability === 'model_download_required') {
        error = 'Todavía no está listo. Comprueba que tienes internet y prueba en unos minutos.';
      } else {
        await start();
      }
    } catch (err) {
      phase = 'idle';
      error = userMessage(err, 'No se ha podido preparar. Comprueba que tienes internet.');
    }
  }

  function undo(): void {
    if (previous === null) return;
    onChange(previous);
    previous = null;
    added = false;
    micButton?.focus();
  }
</script>

<div class={['voice', { big }]} bind:this={root}>
  <p class="visually-hidden" role="status">{announcement}</p>
  {#if phase === 'download' || phase === 'downloading'}
    <div class="panel" role="group" aria-label="Dictado" tabindex="-1" bind:this={panel}>
      <p>Para dictar, el móvil necesita descargar el español. Hace falta internet solo esta vez.</p>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine wide"
        aria-disabled={phase === 'downloading'}
        bind:this={mainButton}
        onclick={() => void download()}
      >
        {phase === 'downloading' ? 'Descargando… puede tardar' : 'Descargar'}
      </button>
    </div>
  {:else if open}
    <div class="panel" role="group" aria-label="Dictado" tabindex="-1" bind:this={panel}>
      <p class="state">
        <span class={['dot', { on: phase === 'listening' }]} style:--level={level}></span>
        {#if phase === 'starting'}
          Un momento…
        {:else if phase === 'listening'}
          Te escucho…
        {:else if phase === 'paused'}
          {pauseText}
        {:else}
          Escribiendo lo que has dicho…
        {/if}
      </p>
      {#if heard}<p class="heard">{heard}</p>{/if}
      {#if phase === 'paused'}
        <button type="button" class="btn-pill btn-neutral wide" onclick={() => void resume()}>
          <Icon name="mic" />
          Seguir hablando
        </button>
      {/if}
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        aria-disabled={phase === 'starting' || phase === 'closing'}
        bind:this={mainButton}
        onclick={finish}
      >
        Ya está
      </button>
    </div>
  {:else}
    <div class="actions">
      <button
        type="button"
        class={big ? 'round-mic' : 'btn-pill btn-neutral'}
        bind:this={micButton}
        onclick={() => void start()}
      >
        <Icon name="mic" size={big ? 52 : 24} />
        <span>{label}</span>
      </button>
      {#if canUndo}
        <button type="button" class="btn-pill btn-plain" onclick={undo}>Deshacer</button>
      {/if}
    </div>
  {/if}
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
</div>

<style>
  .voice {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.6rem;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.6rem;
  }

  .actions .btn-pill {
    min-block-size: 3.5rem;
  }

  .big .actions {
    flex-direction: column;
  }

  .round-mic {
    display: grid;
    place-items: center;
    align-content: center;
    gap: 0.2rem;
    /* Nunca más ancho que la pantalla, y siempre redondo. */
    inline-size: min(9rem, 100%);
    min-block-size: min(9rem, calc(100vw - min(2rem, 44px)));
    padding: min(1rem, 18px);
    text-align: center;
    overflow-wrap: anywhere;
    border: 0;
    border-radius: 50%;
    background: var(--color-action);
    color: var(--text-on-accent);
    box-shadow: var(--shadow-cta);
    font-size: 1.15rem;
    font-weight: 800;
    cursor: pointer;
  }

  .panel {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.9rem;
    padding: min(1.1rem, 22px);
    border-radius: var(--radius-md);
    background: var(--color-tangerine-soft);
  }

  .panel:focus-visible {
    outline: 3px solid var(--focus-ring);
    outline-offset: 3px;
    box-shadow: 0 0 0 3px var(--focus-ring-halo);
  }

  .state {
    display: flex;
    align-items: center;
    gap: 0.8rem;
    font-size: 1.2rem;
    font-weight: 800;
    overflow-wrap: anywhere;
  }

  /* Guiones solo cuando la letra es grande respecto al ancho. */
  .panel {
    container-type: inline-size;
  }

  @container (max-width: 12em) {
    .state {
      hyphens: auto;
    }
  }

  .dot {
    flex: none;
    inline-size: 1.1rem;
    block-size: 1.1rem;
    border-radius: 50%;
    background: var(--text-secondary);
  }

  .dot.on {
    background: var(--color-action);
    box-shadow: 0 0 0 calc(0.15rem + var(--level) * 0.9rem) rgba(255, 107, 53, 0.3);
    transition: box-shadow 120ms linear;
  }

  .heard {
    font-size: 1.4rem;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  @media (prefers-reduced-motion: reduce) {
    .dot.on {
      box-shadow: none;
      transition: none;
    }
  }
</style>
