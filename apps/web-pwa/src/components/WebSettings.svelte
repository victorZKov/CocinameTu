<script lang="ts">
  import { ConfirmDialog, Icon, userMessage } from '@recetario/ui-shared';
  import { tick } from 'svelte';
  import type { WasmPwaBackend } from '../wasmBackend.js';
  import { visitorDevice } from '../appLinks.js';
  import PhoneCodeDialog from './PhoneCodeDialog.svelte';

  interface Props {
    backend: WasmPwaBackend;
    onReload: () => void;
    onGoHome: () => void;
  }

  let { backend, onReload, onGoHome }: Props = $props();

  // svelte-ignore state_referenced_locally
  let keep = $state(backend.getPersistenceMode() === 'remember_encrypted');
  let connecting = $state(false);
  let confirming = $state(false);
  let error = $state('');
  let persistenceSeq = 0;
  const handheld = visitorDevice() !== 'computer';

  $effect(() => {
    return backend.subscribeState((state) => {
      keep = state.persistenceMode === 'remember_encrypted';
    });
  });

  function setKeep(next: boolean): void {
    // El botón marcado cambia cuando el guardado o el borrado han salido bien, no al pulsar.
    const request = ++persistenceSeq;
    error = '';
    void (async () => {
      try {
        await backend.setPersistenceMode(next ? 'remember_encrypted' : 'ephemeral_ram');
      } catch (err) {
        if (request !== persistenceSeq) return;
        error = userMessage(err, 'No se ha podido cambiar cómo se guardan tus recetas aquí.');
      }
    })();
  }

  async function showPhone(): Promise<void> {
    connecting = false;
    // La ventana se cierra antes de volver a montar la aplicación: WebKit no deja mover el foco si
    // se quita estando abierta.
    await tick();
    onReload();
  }

  async function wipe(): Promise<void> {
    confirming = false;
    error = '';
    try {
      await backend.logoutAndWipeLocalData();
      onGoHome();
    } catch (err) {
      error = userMessage(err, 'No se han podido borrar las recetas de este navegador.');
    }
  }
</script>

<section class="closing" aria-labelledby="closing-title">
  <h2 id="closing-title">Al cerrar esta página</h2>
  <div>
    <button type="button" aria-pressed={keep} onclick={() => setKeep(true)}>
      Guardar mis recetas aquí
    </button>
    <button type="button" aria-pressed={!keep} onclick={() => setKeep(false)}>
      Borrarlas de aquí
    </button>
  </div>
  <p class="lead">
    Las recetas guardadas aquí las puede ver quien use este ordenador. Si lo usan otras personas,
    elige «Borrarlas de aquí».
  </p>
</section>

<ul class="rows">
  <li class={{ 'wide-only': handheld }}>
    <button type="button" class="row" onclick={() => (connecting = true)}>
      <span class="row-icon"><Icon name="code" /></span>
      <span class="row-text">
        <strong>Ver las recetas de mi móvil</strong>
        <small>
          Se copian aquí. Lo que guardes aquí llega también al móvil, que te pregunta antes de cambiar
          una receta suya. Lo que borres aquí sigue en el móvil. Si cierras o recargas la página,
          tendrás que conectar el móvil otra vez
        </small>
      </span>
      <span class="row-arrow"><Icon name="arrow" size={22} /></span>
    </button>
  </li>
  <li>
    <button type="button" class="row" onclick={onGoHome}>
      <span class="row-icon"><Icon name="inbox" /></span>
      <span class="row-text">
        <strong>Instalar la aplicación en el móvil</strong>
        <small>Para hacer fotos a las recetas y el libro</small>
      </span>
      <span class="row-arrow"><Icon name="arrow" size={22} /></span>
    </button>
  </li>
  <li>
    <button type="button" class="row" onclick={() => (confirming = true)}>
      <span class="row-icon"><Icon name="trash" /></span>
      <span class="row-text"><strong>Borrar ahora mis recetas de aquí</strong></span>
    </button>
  </li>
</ul>

{#if error}
  <p class="error-text" role="alert">{error}</p>
{/if}

<PhoneCodeDialog
  {backend}
  open={connecting}
  onClose={() => (connecting = false)}
  onConnected={() => void showPhone()}
/>

<ConfirmDialog
  open={confirming}
  question="¿Borrar tus recetas de este navegador?"
  detail="Se borran las recetas guardadas en este navegador. Las del móvil no se tocan."
  yes="Sí, borrarlas"
  no="No, dejarlas"
  onYes={() => void wipe()}
  onNo={() => (confirming = false)}
/>

<style>
  .closing {
    display: flex;
    flex-direction: column;
    gap: 0.7rem;
  }

  .closing > div {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 7rem), 1fr));
    gap: 0.6rem;
  }

  .closing button {
    min-block-size: 3.8rem;
    padding: 0.5rem 0.8rem;
    border: 2px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
    color: var(--text-primary);
    font-weight: 700;
    cursor: pointer;
  }

  .closing button[aria-pressed='true'] {
    border-color: var(--color-action);
    background: var(--color-tangerine-soft);
  }

  @media (max-width: 767px) {
    .wide-only {
      display: none;
    }
  }
</style>
