<script lang="ts">
  import { onMount } from 'svelte';
  import { readSenderName } from '../senderName.js';
  import type { UnlockWay } from '../types.js';
  import { unlockWith } from '../unlockWay.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    way: UnlockWay | null;
    onUnlock: () => Promise<void>;
  }

  let { way, onUnlock }: Props = $props();

  const name = readSenderName();
  let busy = $state(false);
  let error = $state('');

  async function open(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await onUnlock();
    } catch (err) {
      error = userMessage(err, 'No te hemos reconocido. Prueba otra vez.');
    } finally {
      busy = false;
    }
  }

  // Se pide nada más abrir. Si se cancela, queda el botón.
  onMount(() => void open());
</script>

<div class="lock">
  <p class="logo">CocinameTu</p>
  <h1>Hola{name ? `, ${name}` : ''}</h1>
  <button
    type="button"
    class="btn-pill btn-primary-tangerine main-action"
    disabled={busy}
    onclick={() => void open()}
  >
    {way ? `Abrir con ${unlockWith[way]}` : 'Abrir mis recetas'}
  </button>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
</div>

<style>
  .lock {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 1.4rem;
    padding: 1.5rem max(1.5rem, calc((100vw - 28rem) / 2));
    background: var(--bg-canvas);
    text-align: center;
  }

  h1 {
    font-size: 2.1rem;
  }

  .logo {
    font-family: var(--font-display);
    font-size: 1.4rem;
    font-weight: 800;
    color: var(--color-action);
  }
</style>
