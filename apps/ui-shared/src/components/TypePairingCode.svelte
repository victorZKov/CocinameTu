<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import type { RecetarioBackend } from '../types.js';
  import { userMessage } from '../userMessage.js';
  import ConfirmDialog from './ConfirmDialog.svelte';

  interface Props {
    backend: RecetarioBackend;
    relayUrl: string;
    onOpen: () => void;
    onConnected: () => Promise<void> | void;
    /** La vía de la foto. Se oculta mientras se escribe el código: en pantalla solo hay una acción. */
    children: Snippet;
  }

  let { backend, relayUrl, onOpen, onConnected, children }: Props = $props();

  let open = $state(false);
  let code = $state('');
  let busy = $state(false);
  let error = $state('');
  let question = $state<{ reference: string; ticket: string } | null>(null);
  let titleEl: HTMLHeadingElement | undefined = $state();
  let openButton: HTMLButtonElement | undefined = $state();
  let fieldEl: HTMLInputElement | undefined = $state();

  let canType = $derived(
    Boolean(backend.resolvePairingCode && backend.requestWebPairing && backend.pairWebQrSession),
  );

  async function startTyping(): Promise<void> {
    open = true;
    onOpen();
    await tick();
    titleEl?.focus();
  }

  async function stopTyping(): Promise<void> {
    open = false;
    code = '';
    error = '';
    await tick();
    openButton?.focus();
  }

  async function connect(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy || !backend.resolvePairingCode || !backend.requestWebPairing) return;
    busy = true;
    error = '';
    try {
      const reference = await backend.resolvePairingCode(relayUrl, code);
      const ticket = await backend.requestWebPairing(reference);
      if (ticket === null) await pair(reference, null);
      else question = { reference, ticket };
    } catch (err) {
      await failed(err);
    } finally {
      busy = false;
    }
  }

  async function confirmed(): Promise<void> {
    const accepted = question;
    question = null;
    if (!accepted) return;
    busy = true;
    try {
      await pair(accepted.reference, accepted.ticket);
    } catch (err) {
      await failed(err);
    } finally {
      busy = false;
    }
  }

  async function pair(reference: string, ticket: string | null): Promise<void> {
    await backend.pairWebQrSession?.(relayUrl, reference, 'Ordenador', ticket);
    await stopTyping();
    await onConnected();
  }

  async function failed(err: unknown): Promise<void> {
    error = userMessage(
      err,
      'No se ha podido conectar. Mira el código que sale ahora en el ordenador y escríbelo otra vez.',
    );
    await tick();
    fieldEl?.focus();
  }
</script>

{#if open}
  <h2 bind:this={titleEl} tabindex="-1">Escribir el código</h2>
  <ol>
    <li>En el ordenador, entra en <strong>cocinametu.es</strong></li>
    <li>Pulsa <strong>«Ver las recetas de mi móvil»</strong></li>
    <li>Pulsa <strong>«No puedo hacer la foto»</strong></li>
    <li>Escribe aquí el código que sale</li>
  </ol>
  <p>Escribe solo el código que ves en tu ordenador. Si te lo ha mandado alguien, no lo escribas.</p>
  <form novalidate onsubmit={(event) => void connect(event)}>
    <div class="field">
      <label for="pairing-code">Código del ordenador</label>
      <input
        bind:this={fieldEl}
        bind:value={code}
        id="pairing-code"
        type="text"
        autocomplete="off"
        autocapitalize="off"
        autocorrect="off"
        spellcheck="false"
        enterkeyhint="go"
        readonly={busy}
        aria-invalid={error ? 'true' : undefined}
        aria-describedby={error ? 'pairing-code-error pairing-code-hint' : 'pairing-code-hint'}
      />
      <!-- Siempre presente: un lector de pantalla no anuncia una región que aparece ya con texto. -->
      <div role="status">
        {#if busy}
          <p>Conectando…</p>
        {:else if error}
          <p id="pairing-code-error" class="error-text">{error}</p>
        {/if}
      </div>
      <small id="pairing-code-hint" class="lead">
        Son 16 letras y números. Dan igual las mayúsculas y los espacios.
      </small>
    </div>
    <button
      type="submit"
      class="btn-pill btn-primary-tangerine main-action"
      aria-disabled={busy ? 'true' : undefined}
    >
      Conectar
    </button>
  </form>
  <button type="button" class="btn-pill btn-neutral main-action" onclick={() => void stopTyping()}>
    Prefiero hacer la foto
  </button>
{:else}
  {@render children()}
  {#if canType}
    <button
      bind:this={openButton}
      type="button"
      class="btn-pill btn-neutral main-action"
      onclick={() => void startTyping()}
    >
      Escribir el código
    </button>
  {/if}
{/if}

<ConfirmDialog
  open={question !== null}
  question="¿Conectar ese ordenador?"
  detail="El ordenador de ese código podrá ver y cambiar tus recetas. Di que sí solo si es tuyo o de alguien de confianza."
  yes="Sí, conectar"
  no="No conectar"
  onYes={() => void confirmed()}
  onNo={() => (question = null)}
/>

<style>
  ol {
    margin: 0;
    padding-inline-start: 1.4rem;
    display: grid;
    gap: 0.7rem;
    font-size: 1.1rem;
    overflow-wrap: anywhere;
  }

  form {
    display: grid;
    gap: 1.4rem;
  }

  input {
    font-family: var(--font-mono);
    font-size: 1.25rem;
    text-transform: uppercase;
  }

  [aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
