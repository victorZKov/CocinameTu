<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import Icon from '../components/Icon.svelte';
  import { focusHeading } from '../focusHeading.js';
  import { readSenderName, saveSenderName } from '../senderName.js';
  import { applyLargeText, readLargeText } from '../textSize.js';
  import type { RecetarioBackend, SetupState } from '../types.js';
  import { unlockWith } from '../unlockWay.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    setup: SetupState;
    step: number;
    onStep: (step: number) => void;
    onBack: () => void;
    onLockChanged: () => void;
    onDone: (next: 'add' | 'receive' | 'home') => void;
  }

  let { backend, setup, step, onStep, onBack, onLockChanged, onDone }: Props = $props();

  let name = $state(readSenderName());
  let large = $state(readLargeText());
  let busy = $state(false);
  let error = $state('');

  let pages = $derived<string[]>(
    setup.way && backend.setLock
      ? ['hello', 'name', 'letter', 'lock', 'ready']
      : ['hello', 'name', 'letter', 'ready'],
  );
  let page = $derived(pages[step] ?? 'ready');

  $effect(() => {
    void step;
    error = '';
  });

  let root = $state<HTMLElement>();
  let shownStep: number | undefined;

  $effect(() => {
    if (shownStep !== undefined && shownStep !== step) void focusHeading(root);
    shownStep = step;
  });

  // En la última pantalla ya está todo contestado: si se cierra aquí, el asistente no se repite.
  // Si no se puede guardar ahora, se vuelve a intentar al pulsar uno de los botones.
  $effect(() => {
    if (page === 'ready') backend.finishSetup().catch(() => undefined);
  });

  function setLarge(next: boolean): void {
    large = next;
    applyLargeText(next);
  }

  async function protect(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await backend.setLock?.(true);
      onLockChanged();
      onStep(step + 1);
    } catch (err) {
      error = userMessage(err, 'No te hemos reconocido. Prueba otra vez.');
    } finally {
      busy = false;
    }
  }
</script>

<div class="page welcome" bind:this={root}>
  {#if step > 0}<BackHeader {onBack} />{/if}

  {#if page === 'hello'}
    <div class="center">
      <p class="logo">CocinameTu</p>
      <h1>Las recetas de tu familia, siempre a mano</h1>
      <p class="lead">Vamos a prepararla. Es un momento.</p>
    </div>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => onStep(1)}
    >
      Empezar
    </button>
  {:else if page === 'name'}
    <form
      class="page"
      onsubmit={(event) => {
        event.preventDefault();
        saveSenderName(name);
        onStep(step + 1);
      }}
    >
      <h1><label for="w-name">¿Cómo te llamas?</label></h1>
      <div class="field">
        <input
          id="w-name"
          type="text"
          maxlength="60"
          autocomplete="given-name"
          aria-describedby="w-name-help"
          bind:value={name}
        />
        <small id="w-name-help" class="lead">Lo verá la persona a la que envíes una receta.</small>
      </div>
      <button
        type="submit"
        class="btn-pill btn-primary-tangerine main-action"
        disabled={!name.trim()}
      >
        Siguiente
      </button>
      <button type="button" class="btn-pill btn-plain wide" onclick={() => onStep(step + 1)}>
        Prefiero no decirlo
      </button>
    </form>
  {:else if page === 'letter'}
    <h1>¿Lees bien esta letra?</h1>
    <div class="letters">
      <button type="button" aria-pressed={!large} onclick={() => setLarge(false)}>
        <span>Letra normal</span>
      </button>
      <button type="button" class="big" aria-pressed={large} onclick={() => setLarge(true)}>
        <span>Letra grande</span>
      </button>
    </div>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => onStep(step + 1)}
    >
      Siguiente
    </button>
  {:else if page === 'lock' && setup.way}
    <h1>Que solo tú abras tus recetas</h1>
    <p>
      La aplicación se abrirá con {unlockWith[setup.way]}. No hay que crear una cuenta ni recordar
      otra contraseña.
    </p>
    {#if setup.lock}
      <p class="done"><Icon name="check" /> Ya está activado</p>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        onclick={() => onStep(step + 1)}
      >
        Siguiente
      </button>
    {:else}
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        aria-disabled={busy}
        onclick={() => void protect()}
      >
        Usar {unlockWith[setup.way]}
      </button>
      <button type="button" class="btn-pill btn-plain wide" onclick={() => onStep(step + 1)}>
        Ahora no
      </button>
    {/if}
  {:else}
    <h1>Todo listo{name.trim() ? `, ${name.trim()}` : ''}</h1>
    <p>¿Empezamos con la receta que más te piden?</p>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => onDone('add')}
    >
      Añadir mi primera receta
    </button>
    <button
      type="button"
      class="btn-pill btn-neutral main-action"
      onclick={() => onDone('receive')}
    >
      Me han enviado una
    </button>
    <button type="button" class="btn-pill btn-plain wide" onclick={() => onDone('home')}>
      Verlo después
    </button>
  {/if}

  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
</div>

<style>
  .welcome {
    max-inline-size: 30rem;
    margin-inline: auto;
  }

  .center {
    display: grid;
    gap: 1rem;
    padding-block: 16dvh 2rem;
    text-align: center;
  }

  .center h1 {
    font-size: 2.1rem;
  }

  .logo {
    font-family: var(--font-display);
    font-size: 1.4rem;
    font-weight: 800;
    color: var(--color-action);
  }

  .letters {
    display: grid;
    gap: 0.7rem;
  }

  .letters button {
    min-block-size: 4.2rem;
    border: 2px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
    color: var(--text-primary);
    /* Cada botón enseña su tamaño aunque cambie la raíz: parte de la letra del navegador. */
    font-size: medium;
    font-weight: 700;
    cursor: pointer;
  }

  .letters span {
    font-size: calc(112.5% * var(--letra-sistema, 1));
  }

  .letters .big span {
    font-size: min(162.5% * var(--letra-sistema, 1), 225%);
  }

  .letters button[aria-pressed='true'] {
    border-color: var(--color-action);
    background: var(--color-tangerine-soft);
  }

  .done {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-weight: 700;
    color: var(--color-mint-ink);
  }
</style>
