<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type {
    CollaborativeMailboxView,
    ImportPreview,
    MailboxUnreadableItem,
    RecetarioBackend,
  } from '../types.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    refreshTick?: number;
    /** Solo recoger lo que ya llegó: sin crear buzones ni invitar. */
    pickupOnly?: boolean;
    onNotify: (message: string) => void;
    onPickupPreview?: (previews: ImportPreview[]) => void;
  }

  let { backend, refreshTick = 0, pickupOnly = false, onNotify, onPickupPreview }: Props = $props();

  let boxName = $state('');
  let busy = $state(false);
  let creating = $state(false);
  let pickingBoxId = $state<string | null>(null);
  let error = $state('');
  let checkingPending = $state(false);
  let mailboxes = $state<CollaborativeMailboxView[]>([]);
  let unreadableByBox = $state<Record<string, MailboxUnreadableItem[]>>({});
  let emptyBoxNotice = $state('');
  let waiting = $derived(creating ? 'Creando…' : pickingBoxId ? 'Recogiendo…' : '');

  async function loadMailboxes(): Promise<void> {
    if (!backend.listMailboxes) return;
    try {
      // Los buzones guardados se ven al momento; los envíos se preguntan después al servidor.
      if (mailboxes.length === 0) {
        checkingPending = true;
        mailboxes = await backend.listMailboxes(false);
      }
      mailboxes = await backend.listMailboxes(true);
    } catch (err) {
      error = userMessage(err, 'No se han podido consultar los buzones familiares.');
    } finally {
      checkingPending = false;
    }
  }

  $effect(() => {
    void refreshTick;
    untrack(() => void loadMailboxes());
  });

  async function createMailbox(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const clean = boxName.trim();
    if (clean.length < 3 || busy || !backend.createCollaborativeMailbox) return;
    busy = true;
    creating = true;
    error = '';
    emptyBoxNotice = '';
    try {
      await backend.createCollaborativeMailbox(clean);
      boxName = '';
      await loadMailboxes();
      onNotify('Buzón familiar listo para compartir');
    } catch (err) {
      error = userMessage(err, 'No se pudo crear el buzón.');
    } finally {
      busy = false;
      creating = false;
    }
  }

  async function copyInvite(inviteUrl: string): Promise<void> {
    error = '';
    try {
      if (backend.shareText) {
        await backend.shareText(`Envía tu receta a nuestro libro familiar: ${inviteUrl}`);
        return;
      }
      await navigator.clipboard.writeText(inviteUrl);
      onNotify('Invitación copiada');
    } catch {
      error = 'No se pudo copiar la invitación. Selecciónala y cópiala a mano.';
    }
  }

  async function pickup(boxId: string): Promise<void> {
    if (!backend.pickupMailbox || pickingBoxId) return;
    pickingBoxId = boxId;
    error = '';
    emptyBoxNotice = '';
    try {
      const outcome = await backend.pickupMailbox(boxId);
      if (outcome.unreadable_items.length > 0) {
        unreadableByBox = {
          ...unreadableByBox,
          [boxId]: outcome.unreadable_items,
        };
      } else {
        const next = { ...unreadableByBox };
        delete next[boxId];
        unreadableByBox = next;
      }
      if (outcome.preview) {
        onPickupPreview?.([outcome.preview]);
      } else if (outcome.unreadable_items.length === 0) {
        emptyBoxNotice = `No hay recetas nuevas en «${boxId}».`;
      }
      await loadMailboxes();
    } catch (err) {
      error = userMessage(err, 'No se han podido recoger las recetas de este buzón.');
    } finally {
      pickingBoxId = null;
    }
  }

  async function discardUnreadable(boxId: string): Promise<void> {
    const items = unreadableByBox[boxId] ?? [];
    if (busy || !backend.discardMailboxItems || items.length === 0) return;
    busy = true;
    error = '';
    try {
      await backend.discardMailboxItems(
        boxId,
        items.map((item) => item.item_id),
      );
      const next = { ...unreadableByBox };
      delete next[boxId];
      unreadableByBox = next;
      await loadMailboxes();
      onNotify('Envíos ilegibles descartados');
      // El botón pulsado desaparece con el aviso.
      await tick();
      if (!document.activeElement || document.activeElement === document.body) {
        document.querySelector<HTMLElement>(`[data-pickup="${CSS.escape(boxId)}"]`)?.focus();
      }
    } catch (err) {
      error = userMessage(err, 'No se pudieron limpiar los envíos ilegibles.');
    } finally {
      busy = false;
    }
  }

  function pendingLabel(count: number | null): string {
    if (checkingPending) return 'Comprobando si hay envíos…';
    if (count === null) return 'Sin conexión para comprobar envíos';
    if (count === 0) return 'Sin envíos pendientes';
    return count === 1 ? '1 envío pendiente' : `${count} envíos pendientes`;
  }
</script>

{#if !pickupOnly}
  <form class="mailbox-form" onsubmit={(e) => void createMailbox(e)}>
    <div class="field">
      <label for="family-mailbox-name">Nombre del buzón (ej. libro-abuela)</label>
      <small id="family-mailbox-hint" class="lead">Escribe al menos 3 letras</small>
      <input
        id="family-mailbox-name"
        aria-describedby="family-mailbox-hint"
        type="text"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        bind:value={boxName}
      />
    </div>
    <button
      type="submit"
      class="btn-pill btn-primary-tangerine main-action"
      aria-disabled={busy || boxName.trim().length < 3}
    >
      {creating ? 'Creando…' : 'Crear buzón'}
    </button>
  </form>
{/if}

<!-- Siempre presente: una región que nace con su texto no se lee. Las esperas no se ven aquí
     porque ya las dice el botón. -->
<p role="status" class={{ 'visually-hidden': waiting || !emptyBoxNotice }}>{waiting || emptyBoxNotice}</p>

{#if mailboxes.length > 0}
  <h2>{pickupOnly ? 'Buzones anteriores' : 'Tus buzones familiares'}</h2>
  <ul class="rows">
    {#each mailboxes as box, i (box.box_id)}
      <li class="mailbox-card">
        <div class="mailbox-head">
          <h3 id="mailbox-name-{i}">{box.box_id}</h3>
          <small>{pendingLabel(box.pending_count)}</small>
        </div>
        {#if !pickupOnly}
          <p class="path-text">{box.invite_url}</p>
        {/if}
        <div class="mailbox-actions">
          <button
            type="button"
            class="btn-pill btn-primary-tangerine"
            aria-disabled={pickingBoxId === box.box_id}
            data-pickup={box.box_id}
            aria-describedby="mailbox-name-{i}"
            onclick={() => void pickup(box.box_id)}
          >
            {pickingBoxId === box.box_id ? 'Recogiendo…' : 'Recoger recetas'}
          </button>
          {#if !pickupOnly}
            <button
              type="button"
              class="btn-pill btn-neutral"
              aria-describedby="mailbox-name-{i}"
              onclick={() => void copyInvite(box.invite_url)}
            >
              Compartir invitación
            </button>
          {/if}
        </div>
        {#if (unreadableByBox[box.box_id]?.length ?? 0) > 0}
          <div class="unreadable-note" role="alert">
            <p>
              {(unreadableByBox[box.box_id]?.length ?? 0) === 1
                ? '1 envío no se pudo leer porque estaba dañado o cifrado con otra clave.'
                : `${unreadableByBox[box.box_id]?.length ?? 0} envíos no se pudieron leer porque estaban dañados o cifrados con otra clave.`}
            </p>
            {#if backend.discardMailboxItems}
              <button
                type="button"
                class="btn-pill btn-neutral"
                aria-disabled={busy}
                aria-describedby="mailbox-name-{i}"
                onclick={() => void discardUnreadable(box.box_id)}
              >
                Descartar ilegibles
              </button>
            {/if}
          </div>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

{#if error}
  <p class="error-text" role="alert">{error}</p>
{/if}

<style>
  button[aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .mailbox-form {
    display: grid;
    gap: 0.8rem;
  }

  .mailbox-card {
    display: grid;
    /* El enlace no tiene espacios: sin esto la tarjeta mide lo que mide el enlace. */
    grid-template-columns: minmax(0, 1fr);
    gap: 0.6rem;
    padding: 1rem;
    border-radius: var(--radius-md);
    background: var(--bg-card);
    border: 1px solid var(--border-subtle);
  }

  .mailbox-head {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: baseline;
    gap: 0.5rem;
  }

  .mailbox-head h3 {
    margin: 0;
    font-size: 1.1rem;
    overflow-wrap: anywhere;
  }

  .mailbox-card .path-text {
    overflow-wrap: anywhere;
  }

  .mailbox-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .unreadable-note {
    display: grid;
    gap: 0.5rem;
    padding-top: 0.4rem;
    border-top: 1px solid var(--border-subtle);
  }
</style>
