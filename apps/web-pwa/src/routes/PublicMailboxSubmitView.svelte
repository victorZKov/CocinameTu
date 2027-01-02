<script module lang="ts">
  import type { WrittenRecipe } from '@recetario/ui-shared';

  const empty = (): WrittenRecipe => ({
    title: '',
    servings: 4,
    ingredients: '',
    steps: '',
    note: '',
  });

  // Fuera del componente: si la persona abre otra página del sitio y vuelve, no pierde lo escrito.
  let fields = $state(empty());
</script>

<script lang="ts">
  import {
    focusContent,
    readSenderName,
    RecipeFields,
    saveSenderName,
    userMessage,
  } from '@recetario/ui-shared';
  import { tick } from 'svelte';
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';
  import type { WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    boxId: string;
    fragmentHash: string;
    onGo: (path: string) => void;
  }

  let { backend, boxId, fragmentHash, onGo }: Props = $props();

  let stage = $state<'checking' | 'unusable' | 'writing' | 'sent'>('checking');
  let checkError = $state('');
  let retrying = $state(false);
  let sending = $state(false);
  let sendError = $state('');
  let dictating = $state(false);
  let sentTitle = $state('');
  let sender = $state(readSenderName());
  let form = $state<ReturnType<typeof RecipeFields>>();

  let key = $derived(fragmentHash.replace(/^#/, '').trim());
  let unsent = $derived(
    stage === 'writing' && [fields.title, fields.ingredients, fields.steps].some((t) => t.trim()),
  );

  async function focusTitle(): Promise<void> {
    await tick();
    const title = document.querySelector<HTMLElement>('main h1');
    if (title) focusContent(title);
  }

  async function check(retry = false): Promise<void> {
    const asked = `${boxId}#${key}`;
    if (retry) retrying = true;
    else stage = 'checking';
    let failure = '';
    try {
      await backend.checkMailboxInvite(boxId, key);
    } catch (err) {
      failure = userMessage(err, 'No se ha podido abrir la invitación. Prueba otra vez.');
    }
    if (asked !== `${boxId}#${key}`) return;
    retrying = false;
    checkError = failure;
    stage = failure ? 'unusable' : 'writing';
    if (retry && !failure) await focusTitle();
  }

  $effect(() => {
    void boxId;
    void key;
    void check();
  });

  async function send(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (sending) return;
    sending = true;
    sendError = '';
    try {
      if (form && !(await form.complete())) return;
      saveSenderName(sender);
      const sent = await backend.sendToMailbox(boxId, key, $state.snapshot(fields), sender);
      sentTitle = sent.title;
      fields = empty();
      stage = 'sent';
      window.scrollTo(0, 0);
      await focusTitle();
    } catch (err) {
      sendError = userMessage(err, 'No se ha podido enviar la receta. Prueba otra vez.');
    } finally {
      sending = false;
    }
  }

  async function another(): Promise<void> {
    stage = 'writing';
    window.scrollTo(0, 0);
    await focusTitle();
  }
</script>

<svelte:window
  onbeforeunload={(event) => {
    if (unsent) event.preventDefault();
  }}
/>

<div class="note">
  <SiteHeader {onGo} />
  <main class="page">
    <p class="visually-hidden" role="status">
      {stage === 'checking' || retrying ? 'Abriendo la invitación…' : sending ? 'Enviando…' : ''}
    </p>
    {#if stage === 'checking'}
      <h1>Abriendo la invitación…</h1>
    {:else if stage === 'unusable'}
      <h1>No se ha podido abrir la invitación</h1>
      <p role="alert">{checkError}</p>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        aria-disabled={retrying}
        onclick={() => {
          if (!retrying) void check(true);
        }}
      >
        {retrying ? 'Abriendo…' : 'Probar otra vez'}
      </button>
    {:else if stage === 'sent'}
      <h1>Receta enviada</h1>
      <p>
        «{sentTitle}» ya está en el buzón «{boxId}». Quien te ha invitado la verá cuando recoja las
        recetas en su móvil.
      </p>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        onclick={() => void another()}
      >
        Enviar otra receta
      </button>
      <button type="button" class="btn-pill btn-neutral main-action" onclick={() => onGo('/')}>
        Conocer la aplicación
      </button>
    {:else}
      <form class="page" novalidate onsubmit={(event) => void send(event)}>
        <h1>Envía tu receta al libro familiar</h1>
        <p>
          Te han invitado al buzón «{boxId}». Escribe aquí tu receta y envíala. No hace falta instalar
          nada. Solo la podrá leer quien te ha invitado.
        </p>
        <div class="field">
          <label for="m-sender">Tu nombre (si quieres)</label>
          <small id="m-sender-help" class="lead">Para que sepan de quién es la receta</small>
          <input
            id="m-sender"
            type="text"
            autocomplete="name"
            maxlength="80"
            aria-describedby="m-sender-help"
            bind:value={sender}
          />
        </div>
        <RecipeFields
          bind:this={form}
          {backend}
          voice={null}
          fresh
          need="Para enviarla hacen falta el nombre del plato, los ingredientes y los pasos."
          bind:fields
          bind:dictating
        />
        {#if sendError}<p class="error-text" role="alert">{sendError}</p>{/if}
        <button
          type="submit"
          class="btn-pill btn-primary-tangerine main-action"
          aria-disabled={sending}
        >
          {sending ? 'Enviando…' : 'Enviar la receta'}
        </button>
      </form>
    {/if}
  </main>
  <SiteFooter {onGo} />
</div>

<style>
  .note {
    max-inline-size: 640px;
    margin-inline: auto;
    padding-inline: 1.1rem;
  }
</style>
