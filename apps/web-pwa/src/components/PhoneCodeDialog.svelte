<script lang="ts">
  import type { QrVisualSession, WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    open: boolean;
    onClose: () => void;
    onConnected: () => void;
  }

  let { backend, open, onClose, onConnected }: Props = $props();

  let dialogEl: HTMLDialogElement | undefined = $state();
  let recipesButton: HTMLButtonElement | undefined = $state();
  let session = $state.raw<QrVisualSession | null>(null);
  let failed = $state(false);
  let incomplete = $state(false);

  $effect(() => {
    if (!dialogEl) return;
    if (open && !dialogEl.open) dialogEl.showModal();
    else if (!open && dialogEl.open) dialogEl.close();
  });

  // Al conectar el móvil cambia el contenido de la ventana: el foco pasa a la acción que toca.
  $effect(() => {
    if (incomplete) recipesButton?.focus();
  });

  // El código caduca a los dos minutos: mientras la ventana está abierta se pide otro a tiempo.
  $effect(() => {
    if (!open) return;
    let active = true;
    let stop: (() => void) | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;

    async function renew(): Promise<void> {
      stop?.();
      stop = null;
      clearTimeout(timer);
      try {
        const started = await backend.startQrWebSession(
          (info) => {
            if (!active) return;
            if (info?.skippedDeltas) {
              incomplete = true;
              clearTimeout(timer);
            } else {
              onConnected();
            }
          },
          () => {
            if (active) void renew();
          },
        );
        if (!active) {
          started.stopStream();
          return;
        }
        stop = started.stopStream;
        failed = !started.session.relayOnline;
        session = failed ? null : started.session;
        timer = setTimeout(() => void renew(), (failed ? 15 : started.session.ttlSeconds) * 1000);
      } catch {
        failed = true;
        session = null;
      }
    }

    void renew();
    return () => {
      active = false;
      clearTimeout(timer);
      stop?.();
      session = null;
      failed = false;
      incomplete = false;
    };
  });
</script>

<dialog bind:this={dialogEl} class="bento-dialog" aria-labelledby="phone-code-title" onclose={onClose}>
  <div class="page">
    <h2 id="phone-code-title">Ver las recetas de mi móvil</h2>
    {#if incomplete}
      <p id="phone-code-incomplete">
        El móvil está conectado, pero no han llegado todos los cambios. Si echas en falta alguna
        receta, vuelve a conectar el móvil.
      </p>
      <button
        bind:this={recipesButton}
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        aria-describedby="phone-code-incomplete"
        onclick={onConnected}
      >
        Ver mis recetas
      </button>
    {:else}
      <ol>
        <li>En el móvil, abre CocinameTu y entra en <strong>Ajustes</strong></li>
        <li>Pulsa <strong>«Ver las recetas en el ordenador»</strong></li>
        <li>Haz una foto a este dibujo</li>
      </ol>
      {#if session}
        <svg
          class="code"
          viewBox="0 0 {session.viewBoxSize} {session.viewBoxSize}"
          shape-rendering="crispEdges"
          role="img"
          aria-label="Código para conectar con el móvil"
        >
          <rect width="100%" height="100%" fill="#fff" />
          <path d={session.pathD} fill="#1E1916" />
        </svg>
      {:else if failed}
        <p class="error-text" role="alert">
          Ahora no se puede conectar con el móvil. Comprueba la conexión a internet.
        </p>
      {:else}
        <p class="lead" role="status">Preparando el código…</p>
      {/if}
    {/if}
    <button type="button" class="btn-pill btn-neutral main-action" onclick={onClose}>Cerrar</button>
  </div>
</dialog>

<style>
  ol {
    margin: 0;
    padding-inline-start: 1.4rem;
    display: grid;
    gap: 0.4rem;
  }

  .code {
    inline-size: min(100%, 20rem);
    margin-inline: auto;
    border-radius: var(--radius-sm);
  }
</style>
