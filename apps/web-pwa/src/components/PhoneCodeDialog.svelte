<script lang="ts">
  import type { PairedInfo, QrVisualSession, TypedCodeView, WasmPwaBackend } from '../wasmBackend.js';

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
  let typed = $state(false);
  let code = $state.raw<TypedCodeView | null>(null);
  let codeChanged = $state(false);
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

  $effect(() => {
    if (!open) typed = false;
  });

  // El código caduca: mientras la ventana está abierta se pide otro a tiempo.
  $effect(() => {
    if (!open) return;
    const byText = typed;
    let active = true;
    let codeShown = false;
    let stop: (() => void) | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;

    function paired(info: PairedInfo): void {
      if (!active) return;
      if (info?.skippedDeltas) {
        incomplete = true;
        clearTimeout(timer);
      } else {
        onConnected();
      }
    }

    function expired(): void {
      if (active) void renew();
    }

    async function start(): Promise<{ stopStream: () => void; ttlSeconds: number | null }> {
      if (!byText) {
        const started = await backend.startQrWebSession(paired, expired);
        const usable = started.session.relayOnline;
        if (active) session = usable ? started.session : null;
        return {
          stopStream: started.stopStream,
          ttlSeconds: usable ? started.session.ttlSeconds : null,
        };
      }
      const started = await backend.startTypedCodeSession(paired, expired);
      if (active) {
        codeChanged = codeShown;
        code = started.code;
        codeShown ||= started.code !== null;
      }
      return { stopStream: started.stopStream, ttlSeconds: started.code?.ttlSeconds ?? null };
    }

    async function renew(): Promise<void> {
      stop?.();
      stop = null;
      clearTimeout(timer);
      try {
        const started = await start();
        if (!active) {
          started.stopStream();
          return;
        }
        stop = started.stopStream;
        failed = started.ttlSeconds === null;
        timer = setTimeout(() => void renew(), (started.ttlSeconds ?? 15) * 1000);
      } catch {
        if (!active) return;
        failed = true;
        session = null;
        code = null;
      }
    }

    void renew();
    return () => {
      active = false;
      clearTimeout(timer);
      stop?.();
      session = null;
      code = null;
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
        {#if typed}
          <li>
            Pulsa <strong>«Escribir el código»</strong> y escribe estas letras y números
          </li>
        {:else}
          <li>Haz una foto a este dibujo</li>
        {/if}
      </ol>
      <!-- Siempre presente: un lector de pantalla no anuncia una región que aparece ya con texto. -->
      <div class={['typed', { idle: !typed }]} role="status">
        {#if typed && code}
          {#if codeChanged}<p><strong>El código ha cambiado. Escribe este.</strong></p>{/if}
          <p class="typed-code">
            <span class="visually-hidden">{code.spoken}</span>
            <span aria-hidden="true">
              <span class="pair">{code.groups.slice(0, 2).join(' ')}</span>
              <span class="pair">{code.groups.slice(2).join(' ')}</span>
            </span>
          </p>
          <p class="lead">
            Vale {Math.round(code.ttlSeconds / 60)} minutos. Después sale otro.
          </p>
        {:else if typed && failed}
          <p class="error-text">
            Ahora no se puede conectar con el móvil. Comprueba la conexión a internet.
          </p>
        {:else if typed}
          <p class="lead">Preparando el código…</p>
        {/if}
      </div>
      {#if !typed && session}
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
      {:else if !typed && failed}
        <p class="error-text" role="alert">
          Ahora no se puede conectar con el móvil. Comprueba la conexión a internet.
        </p>
      {:else if !typed}
        <p class="lead" role="status">Preparando el código…</p>
      {/if}
      <button
        type="button"
        class="btn-pill btn-neutral main-action"
        onclick={() => (typed = !typed)}
      >
        {typed ? 'Prefiero hacer la foto' : 'No puedo hacer la foto'}
      </button>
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
    overflow-wrap: anywhere;
  }

  .code {
    inline-size: min(100%, 20rem);
    margin-inline: auto;
    border-radius: var(--radius-sm);
  }

  .typed {
    display: grid;
    gap: 0.6rem;
  }

  /* Vacía no debe dejar un hueco en la columna. */
  .typed.idle {
    position: absolute;
  }

  .typed-code {
    font-family: var(--font-mono);
    font-size: 1.75rem;
    font-weight: 700;
    line-height: 1.5;
    text-align: center;
    word-spacing: 0.15em;
    user-select: text;
  }

  .typed-code .visually-hidden {
    user-select: none;
  }

  /* Cada mitad salta de línea entera; solo se parte si no cabe. */
  .pair {
    display: inline-block;
  }
</style>
