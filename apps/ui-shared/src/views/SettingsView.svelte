<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import { deliverFile, readFileAsBase64 } from '../browserFiles.js';
  import BackHeader from '../components/BackHeader.svelte';
  import ConfirmDialog from '../components/ConfirmDialog.svelte';
  import FamilyMailboxPanel from '../components/FamilyMailboxPanel.svelte';
  import Icon from '../components/Icon.svelte';
  import PrivacyText from '../components/PrivacyText.svelte';
  import TypePairingCode from '../components/TypePairingCode.svelte';
  import { photoToLuma } from '../photo.js';
  import { prepareCoverForSharing } from '../sharePhoto.js';
  import { focusHeading } from '../focusHeading.js';
  import { applyLargeText, readLargeText } from '../textSize.js';
  import type {
    AppView,
    ImportPreview,
    LinkedBrowserView,
    RecetarioBackend,
    RecipeCardItem,
    SetupState,
    SyncPullResult,
  } from '../types.js';
  import { unlockWith } from '../unlockWay.js';
  import { userMessage } from '../userMessage.js';

  type Panel = Extract<AppView, { name: 'settings' }>['panel'];

  interface Props {
    backend: RecetarioBackend;
    recipes: RecipeCardItem[];
    panel: Panel;
    setup: SetupState;
    onLockChanged: () => void;
    onGo: (panel: Panel) => void;
    onBack: () => void;
    onNotify: (message: string) => void;
    onRestored?: () => Promise<void> | void;
    onSyncConflicts?: (previews: ImportPreview[]) => void;
    mailboxRefreshTick?: number;
    /** Abre los buzones compartidos. Ausente donde no los hay. */
    onSpaces?: () => void;
    /** Ajustes propios de la web. */
    extra?: Snippet;
  }

  let {
    backend,
    recipes,
    panel,
    setup,
    onLockChanged,
    onGo,
    onBack,
    onNotify,
    onRestored,
    onSyncConflicts,
    mailboxRefreshTick = 0,
    onSpaces,
    extra,
  }: Props = $props();

  let large = $state(readLargeText());
  let password = $state('');
  let busy = $state(false);
  let error = $state('');
  let saved = $state(false);
  /** La copia completa se recupera por otro camino que la normal. */
  let savedFull = $state(false);
  let savedPath = $state<string | null>(null);
  let restoreFileName = $state('');
  let restoreBytesB64 = $state('');
  let restorePassphrase = $state('');
  let askRestoreConfirm = $state(false);
  let restored = $state(false);

  let root = $state<HTMLElement>();

  // Al terminar la copia o la restauración desaparece el botón pulsado.
  $effect(() => {
    if (saved || restored) void focusHeading(root);
  });
  let computers = $state<LinkedBrowserView[]>([]);
  let syncing = $state(false);
  let disconnectQuestion = $state<LinkedBrowserView | null>(null);
  let computersTitle = $state<HTMLHeadingElement>();
  let photoInput = $state<HTMLInputElement>();
  let syncStatus = $state('');
  /** Los cambios se han pedido con el botón, no al abrir la pantalla. */
  let askedSync = $state(false);
  let pairingQuestion = $state<{ code: string; ticket: string } | null>(null);
  let canConnect = $derived(
    Boolean(backend.requestWebPairing && backend.pairWebQrSession && backend.readQrPhoto),
  );
  let canRestore = $derived(Boolean(backend.restoreBackup));
  let canManageMailboxes = $derived(Boolean(backend.listMailboxes && backend.pickupMailbox));
  /** Envíos sin recoger de los buzones de la versión 1.0.3, que ya no se crean. */
  let oldMailboxPending = $state(0);
  /** La misma espera que dice el botón pulsado, para quien no ve la pantalla. */
  let waiting = $derived.by(() => {
    if (panel === 'copy') return busy ? 'Guardando…' : '';
    if (panel === 'restore') return busy ? 'Restaurando…' : '';
    if (panel !== 'computer') return '';
    if (busy) return 'Conectando…';
    return syncing && askedSync ? 'Comprobando cambios…' : '';
  });
  /** El archivo guardado, que aparece a la vez que la pantalla de copia hecha. */
  let savedNotice = $derived(
    panel === 'copy' && saved
      ? `Copia hecha.${savedPath ? ` Guardada en: ${savedPath}` : ''}`
      : '',
  );

  $effect(() => {
    void panel;
    error = '';
    pairingQuestion = null;
    disconnectQuestion = null;
    saved = false;
    savedFull = false;
    password = '';
    restoreFileName = '';
    restoreBytesB64 = '';
    restorePassphrase = '';
    askRestoreConfirm = false;
    restored = false;
    syncStatus = '';
    if (panel === 'computer') void loadComputers(true);
  });

  $effect(() => {
    void mailboxRefreshTick;
    if (!panel && onSpaces && canManageMailboxes) void countOldMailboxPending();
  });

  async function countOldMailboxPending(): Promise<void> {
    try {
      if ((await backend.listMailboxes?.(false))?.length === 0) return;
      const boxes = (await backend.listMailboxes?.(true)) ?? [];
      oldMailboxPending = boxes.reduce((sum, box) => sum + (box.pending_count ?? 0), 0);
    } catch {
      // Sin conexión no se sabe si hay envíos: se pregunta la próxima vez que se abra Ajustes.
    }
  }

  function stillListed(entry: LinkedBrowserView): boolean {
    return !entry.revoked || entry.revocation_pending;
  }

  /** «el 3 de enero a las 18:20»: es lo único que distingue un ordenador de otro. */
  function connectedAt(unix: number): string {
    const date = new Date(unix * 1000);
    const day = date.toLocaleDateString('es-ES', {
      day: 'numeric',
      month: 'long',
      year: date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric',
    });
    const time = date.toLocaleTimeString('es-ES', { hour: '2-digit', minute: '2-digit' });
    return `el ${day} a las ${time}`;
  }

  function formatSyncSummary(res: SyncPullResult): string {
    const parts: string[] = [];
    if (res.saved_new > 0) {
      parts.push(
        res.saved_new === 1 ? '1 receta nueva recibida' : `${res.saved_new} recetas nuevas recibidas`,
      );
    }
    if (res.conflicts_count > 0) {
      parts.push(
        res.conflicts_count === 1
          ? '1 receta con cambios por revisar'
          : `${res.conflicts_count} recetas con cambios por revisar`,
      );
    }
    if (res.skipped_deltas > 0) {
      const missing =
        res.skipped_deltas === 1
          ? 'Falta 1 cambio hecho en el ordenador.'
          : `Faltan ${res.skipped_deltas} cambios hechos en el ordenador.`;
      const received = parts.length > 0 ? `${parts.join(' · ')}. ` : '';
      return `${received}${missing} Si no ves una receta, ábrela en el ordenador y guárdala otra vez.`;
    }
    return parts.length > 0 ? parts.join(' · ') : 'Todo está al día.';
  }

  async function syncFromComputers(silentOnEmpty: boolean): Promise<void> {
    if (!backend.pullLinkedBrowsersSync || syncing) return;
    syncing = true;
    askedSync = !silentOnEmpty;
    // Vacía el mensaje anterior para que se vuelva a leer aunque diga lo mismo.
    if (askedSync) syncStatus = '';
    error = '';
    try {
      const res = await backend.pullLinkedBrowsersSync();
      if (panel !== 'computer') return;
      if (res.revoked_channels.length > 0) {
        const list = (await backend.listLinkedBrowsers?.()) ?? [];
        computers = list.filter(stillListed);
      }
      if (res.saved_new > 0) {
        await onRestored?.();
      }
      if (res.import_previews.length > 0) {
        onSyncConflicts?.(res.import_previews);
      }
      const hasChanges =
        res.saved_new > 0 ||
        res.conflicts_count > 0 ||
        res.skipped_deltas > 0;
      if (hasChanges || !silentOnEmpty) {
        syncStatus = formatSyncSummary(res);
      }
      if (hasChanges) {
        onNotify(syncStatus);
      }
    } catch (err) {
      if (panel === 'computer' && !silentOnEmpty) {
        error = userMessage(err, 'No se han podido comprobar los cambios del ordenador.');
      }
      onSyncConflicts?.((await backend.pendingSyncConflicts?.().catch(() => [])) ?? []);
    } finally {
      syncing = false;
    }
  }

  async function loadComputers(pullChanges = false): Promise<void> {
    try {
      const list = (await backend.listLinkedBrowsers?.()) ?? [];
      if (panel === 'computer') {
        computers = list.filter(stillListed);
        if (pullChanges && computers.length > 0) {
          void syncFromComputers(true);
        }
      }
    } catch (err) {
      if (panel === 'computer') {
        error = userMessage(err, 'No se han podido consultar los ordenadores conectados.');
      }
    }
  }

  function setLarge(next: boolean): void {
    large = next;
    applyLargeText(next);
  }

  async function setLock(enabled: boolean): Promise<void> {
    if (busy || enabled === setup.lock) return;
    busy = true;
    error = '';
    try {
      await backend.setLock?.(enabled);
      onLockChanged();
    } catch (err) {
      error = userMessage(err, 'No te hemos reconocido. Prueba otra vez.');
    } finally {
      busy = false;
    }
  }

  async function saveCopy(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    savedPath = null;
    try {
      const covers: Record<string, string> = {};
      for (const recipe of recipes) {
        if (!recipe.cover_data_url) continue;
        const reduced = await prepareCoverForSharing(recipe.cover_data_url);
        if (reduced) covers[recipe.doc.id] = reduced;
      }
      const file = await backend.exportCocinaFile(
        {
          recipe_ids: recipes.map((recipe) => recipe.doc.id),
          bundle_title: 'Copia de mis recetas',
          shared_by: null,
          covers,
        },
        password.trim() ? password : null,
      );
      if (file.bytes_b64) {
        const result = await deliverFile(
          backend,
          file.filename,
          file.bytes_b64,
          'application/vnd.cocinametu.bundle',
        );
        if (!result.saved) return;
        savedPath = result.savedPath ?? file.saved_path;
      } else {
        savedPath = file.saved_path;
      }
      saved = true;
    } catch (err) {
      error = userMessage(err, 'No se ha podido guardar la copia.');
    } finally {
      busy = false;
    }
  }

  async function saveFullBackup(): Promise<void> {
    if (busy) return;
    if (!backend.exportEncryptedBackup) return;
    busy = true;
    error = '';
    savedPath = null;
    try {
      const file = await backend.exportEncryptedBackup(password.trim() ? password : null);
      const result = await deliverFile(
        backend,
        file.filename,
        file.bytes_b64,
        'application/octet-stream',
      );
      if (!result.saved) return;
      savedPath = result.savedPath;
      savedFull = true;
      saved = true;
    } catch (err) {
      error = userMessage(err, 'No se ha podido guardar la copia completa.');
    } finally {
      busy = false;
    }
  }

  async function pickBackupFile(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    error = '';
    try {
      restoreBytesB64 = await readFileAsBase64(file);
      restoreFileName = file.name;
    } catch (err) {
      restoreBytesB64 = '';
      restoreFileName = '';
      error = userMessage(err, 'No se ha podido leer ese archivo.');
    }
  }

  async function performRestore(): Promise<void> {
    if (!backend.restoreBackup || !restoreBytesB64 || busy) return;
    busy = true;
    error = '';
    try {
      await backend.restoreBackup(restoreBytesB64, restorePassphrase.trim() || null);
      await onRestored?.();
      restored = true;
      onNotify('Copia de seguridad restaurada');
    } catch (err) {
      error = userMessage(err, 'No se ha podido restaurar la copia de seguridad.');
    } finally {
      busy = false;
    }
  }

  async function connect(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file || !backend.readQrPhoto || !backend.requestWebPairing || busy) return;
    busy = true;
    error = '';
    try {
      const { width, height, lumaB64 } = await photoToLuma(file);
      const code = await backend.readQrPhoto(width, height, lumaB64);
      const ticket = await backend.requestWebPairing(code);
      if (ticket === null) await pair(code, null);
      else pairingQuestion = { code, ticket };
    } catch (err) {
      connectFailed(err);
    } finally {
      busy = false;
    }
    // El control de la foto pierde el foco mientras está desactivado.
    if (!pairingQuestion) await focusIfLost(() => photoInput);
  }

  function rejectPairing(): void {
    pairingQuestion = null;
    void focusIfLost(() => photoInput);
  }

  async function confirmPairing(): Promise<void> {
    const question = pairingQuestion;
    pairingQuestion = null;
    if (!question) return;
    busy = true;
    // La pregunta desaparece ya; conectar puede tardar.
    await focusIfLost(() => photoInput);
    try {
      await pair(question.code, question.ticket);
    } catch (err) {
      connectFailed(err);
    } finally {
      busy = false;
    }
    await focusIfLost(() => photoInput);
  }

  async function pair(code: string, ticket: string | null): Promise<void> {
    await backend.pairWebQrSession?.('https://cocinametu.es', code, 'Ordenador', ticket);
    await computerConnected();
  }

  async function computerConnected(): Promise<void> {
    await loadComputers();
    onNotify('Listo. Mira la pantalla del ordenador.');
  }

  function connectFailed(err: unknown): void {
    error = userMessage(
      err,
      'No se ha podido conectar. El código cambia cada dos minutos: haz otra foto.',
    );
  }

  function askDisconnect(computer: LinkedBrowserView): void {
    // Con la anulación pendiente ya se dijo que sí: solo falta avisar al servidor.
    if (computer.revocation_pending) void disconnect(computer.channel_id);
    else disconnectQuestion = computer;
  }

  async function confirmDisconnect(): Promise<void> {
    const computer = disconnectQuestion;
    disconnectQuestion = null;
    if (!computer) return;
    await disconnect(computer.channel_id);
    await focusIfLost(() => computersTitle ?? photoInput);
  }

  /** Mueve el foco solo si se ha quedado sin sitio porque ha desaparecido lo que lo tenía. */
  async function focusIfLost(target: () => HTMLElement | undefined): Promise<void> {
    await tick();
    if (panel !== 'computer') return;
    if (document.activeElement && document.activeElement !== document.body) return;
    target()?.focus();
  }

  async function disconnect(channelId: string): Promise<void> {
    error = '';
    try {
      await backend.revokeLinkedBrowser?.(channelId);
      await loadComputers();
      onNotify('Ordenador desconectado');
    } catch (err) {
      // La lista se vuelve a leer porque la desconexión puede haber quedado pendiente.
      await loadComputers();
      error = userMessage(err, 'No se ha podido desconectar. Comprueba la conexión a internet.');
    }
  }
</script>

<div class="page" bind:this={root}>
  {#if panel === 'copy'}
    <BackHeader {onBack} />
    {#if saved}
      <h1>Copia hecha</h1>
      {#if savedPath}
        <p>Guardada en: <span class="path-text">{savedPath}</span></p>
      {/if}
      <p>
        Guárdala en un sitio seguro. Para recuperar tus recetas,
        {savedFull
          ? 'entra en «Ajustes», elige «Restaurar una copia» y abre ese archivo.'
          : 'entra en «Añadir una receta», elige «Me la han enviado» y abre ese archivo.'}
      </p>
      <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
        Listo
      </button>
    {:else}
      <h1>Guardar una copia</h1>
      <p>
        Se crea un archivo con {recipes.length === 1 ? 'tu receta' : `tus ${recipes.length} recetas`}.
        Te sirve si cambias de teléfono o lo pierdes.
      </p>
      {#if !password.trim()}
        <p class="lead">
          Sin contraseña, cualquiera que tenga el archivo puede abrirlo y ver tus recetas.
        </p>
      {/if}
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        disabled={recipes.length === 0}
        aria-disabled={busy}
        onclick={() => void saveCopy()}
      >
        {busy ? 'Guardando…' : 'Guardar la copia'}
      </button>
      <details>
        <summary>Ponerle una contraseña</summary>
        <div class="field">
          <label for="copy-pass">Contraseña</label>
          <input
            id="copy-pass"
            type="text"
            autocomplete="off"
            aria-describedby="copy-pass-help"
            bind:value={password}
          />
          <small id="copy-pass-help" class="lead">Apúntala en un papel. Sin ella no se puede abrir la copia.</small>
        </div>
      </details>
      {#if backend.exportEncryptedBackup}
        <button
          type="button"
          class="btn-pill btn-plain wide"
          aria-disabled={busy}
          onclick={() => void saveFullBackup()}
        >
          Guardar copia completa (con fotos)
        </button>
        <p class="lead">
          Guarda todo lo que hay en la aplicación. Se recupera en «Restaurar una copia».
        </p>
      {/if}
    {/if}
  {:else if panel === 'restore'}
    <BackHeader {onBack} />
    {#if restored}
      <h1>Copia restaurada</h1>
      <p>Tu recetario ha vuelto al estado de la copia de seguridad elegida.</p>
      <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
        Listo
      </button>
    {:else}
      <h1>Restaurar copia de seguridad</h1>
      <p>
        Elige una copia completa. Todas las recetas y fotos que tienes ahora se cambiarán por las de
        esa copia.
      </p>
      <label class="btn-pill btn-plain wide photo-button">
        {restoreFileName ? `Archivo elegido: ${restoreFileName}` : 'Elegir archivo de copia'}
        <input
          type="file"
          accept=".tar.zst,.enc,application/octet-stream"
          disabled={busy}
          onchange={pickBackupFile}
        />
      </label>
      <div class="field">
        <label for="restore-pass">Contraseña (si le pusiste una)</label>
        <input
          id="restore-pass"
          type="password"
          autocomplete="off"
          bind:value={restorePassphrase}
        />
      </div>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        disabled={!restoreBytesB64}
        aria-disabled={busy}
        onclick={() => {
          if (!busy) askRestoreConfirm = true;
        }}
      >
        {busy ? 'Restaurando…' : 'Restaurar copia'}
      </button>
    {/if}
  {:else if panel === 'computer'}
    <BackHeader {onBack} />
    <h1>Ver las recetas en el ordenador</h1>
    <TypePairingCode
      {backend}
      relayUrl="https://cocinametu.es"
      onOpen={() => (error = '')}
      onConnected={computerConnected}
    >
      <ol class="how">
        <li>En el ordenador, entra en <strong>cocinametu.es</strong></li>
        <li>Pulsa <strong>«Ver las recetas de mi móvil»</strong></li>
        <li>Haz una foto al dibujo de cuadritos que sale</li>
      </ol>
      <label class="btn-pill btn-primary-tangerine main-action photo-button">
        <Icon name="camera" />
        {busy ? 'Conectando…' : 'Hacer la foto'}
        <input
          bind:this={photoInput}
          type="file"
          accept="image/*"
          capture="environment"
          aria-disabled={busy}
          onclick={(event) => {
            if (busy) event.preventDefault();
          }}
          onchange={connect}
        />
      </label>
    </TypePairingCode>
    <p role="status" class={{ 'visually-hidden': !syncStatus }}>{syncStatus}</p>
    {#if computers.length > 0}
      <h2 bind:this={computersTitle} tabindex="-1">Ordenadores conectados</h2>
      {#if backend.pullLinkedBrowsersSync}
        <button
          type="button"
          class="btn-pill btn-plain wide"
          aria-disabled={syncing || busy}
          onclick={() => {
            if (!syncing && !busy) void syncFromComputers(false);
          }}
        >
          {syncing ? 'Comprobando cambios…' : 'Traer cambios del ordenador'}
        </button>
      {/if}
      <ul class="rows">
        {#each computers as computer (computer.channel_id)}
          <li class="row computer">
            <span class="row-text">
              <strong>{computer.device_label}</strong>
              <small>Conectado {connectedAt(computer.paired_at_unix)}</small>
              {#if computer.revocation_pending}
                <span>Pendiente de anular</span>
                <span>
                  Todavía puede ver tus recetas. Se volverá a intentar cuando haya conexión.
                </span>
              {/if}
            </span>
            <button
              type="button"
              class="btn-pill btn-neutral"
              aria-label="{computer.revocation_pending
                ? 'Probar otra vez a desconectar'
                : 'Desconectar'} el ordenador conectado {connectedAt(computer.paired_at_unix)}"
              onclick={() => askDisconnect(computer)}
            >
              {computer.revocation_pending ? 'Probar otra vez' : 'Desconectar'}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  {:else if panel === 'mailbox' && canManageMailboxes}
    <BackHeader {onBack} />
    {#if onSpaces}
      <h1>Recetas por recoger</h1>
      <p class="lead">Te las enviaron a un buzón de la versión anterior.</p>
    {:else}
      <h1>Recibir recetas de la familia</h1>
      <p class="lead">
        Crea un punto de entrega privado para tu libro y recoge aquí las recetas que te envíen.
      </p>
    {/if}
    <FamilyMailboxPanel
      {backend}
      pickupOnly={Boolean(onSpaces)}
      refreshTick={mailboxRefreshTick}
      {onNotify}
      onPickupPreview={onSyncConflicts}
    />
  {:else if panel === 'privacy'}
    <BackHeader {onBack} />
    <h1>Privacidad</h1>
    <PrivacyText />
  {:else}
    <h1>Ajustes</h1>

    <section class="letter" aria-labelledby="letter-title">
      <h2 id="letter-title">Tamaño de la letra</h2>
      <div>
        <button type="button" aria-pressed={!large} onclick={() => setLarge(false)}>Normal</button>
        <button type="button" class="big" aria-pressed={large} onclick={() => setLarge(true)}>
          Grande
        </button>
      </div>
    </section>

    {#if setup.way && backend.setLock}
      <section class="letter" aria-labelledby="lock-title">
        <h2 id="lock-title">Abrir la aplicación con {unlockWith[setup.way]}</h2>
        <div>
          <button type="button" aria-pressed={setup.lock} onclick={() => void setLock(true)}>
            Sí
          </button>
          <button type="button" aria-pressed={!setup.lock} onclick={() => void setLock(false)}>
            No
          </button>
        </div>
      </section>
    {/if}

    <ul class="rows">
      <li>
        <button type="button" class="row" onclick={() => onGo('copy')}>
          <span class="row-icon"><Icon name="copy" /></span>
          <span class="row-text">
            <strong>Guardar una copia</strong>
            <small>Por si cambias de teléfono</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
      {#if canRestore}
        <li>
          <button type="button" class="row" onclick={() => onGo('restore')}>
            <span class="row-icon"><Icon name="copy" /></span>
            <span class="row-text">
              <strong>Restaurar una copia</strong>
              <small>Sustituye tus recetas actuales por las de una copia</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
      {/if}
      {#if canConnect}
        <li>
          <button type="button" class="row" onclick={() => onGo('computer')}>
            <span class="row-icon"><Icon name="computer" /></span>
            <span class="row-text">
              <strong>Ver las recetas en el ordenador</strong>
              <small>Con una foto o con un código</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
      {/if}
      {#if onSpaces}
        <li>
          <button type="button" class="row" onclick={onSpaces}>
            <span class="row-icon"><Icon name="mailbox" /></span>
            <span class="row-text">
              <strong>Buzones</strong>
              <small>Comparte recetas con tu familia o tus amigos</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
        {#if oldMailboxPending > 0}
          <li>
            <button type="button" class="row" onclick={() => onGo('mailbox')}>
              <span class="row-icon"><Icon name="inbox" /></span>
              <span class="row-text">
                <strong>Recetas por recoger</strong>
                <small>Te las enviaron a un buzón de la versión anterior</small>
              </span>
              <span class="row-arrow"><Icon name="arrow" size={22} /></span>
            </button>
          </li>
        {/if}
      {:else if canManageMailboxes}
        <li>
          <button type="button" class="row" onclick={() => onGo('mailbox')}>
            <span class="row-icon"><Icon name="inbox" /></span>
            <span class="row-text">
              <strong>Recibir recetas de la familia</strong>
              <small>Recoge los envíos de tu libro familiar</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
      {/if}
    </ul>

    {@render extra?.()}

    <ul class="rows">
      <li>
        <button type="button" class="row" onclick={() => onGo('privacy')}>
          <span class="row-icon"><Icon name="lock" /></span>
          <span class="row-text">
            <strong>Privacidad</strong>
            <small>Qué pasa con tus recetas y tus datos</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
    </ul>
  {/if}

  <p class="visually-hidden" role="status">{waiting || savedNotice}</p>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
</div>

{#if pairingQuestion}
  <ConfirmDialog
    open
    question="¿Conectar ese ordenador?"
    detail="El ordenador de la foto podrá ver y cambiar tus recetas. Di que sí solo si es tuyo o de alguien de confianza."
    yes="Sí, conectar"
    no="No conectar"
    onYes={() => void confirmPairing()}
    onNo={rejectPairing}
  />
{/if}

<ConfirmDialog
  open={disconnectQuestion !== null}
  question="¿Desconectar ese ordenador?"
  detail={disconnectQuestion
    ? `El ordenador conectado ${connectedAt(disconnectQuestion.paired_at_unix)} dejará de ver tus recetas. Para verlas otra vez habrá que hacer otra foto.`
    : ''}
  yes="Sí, desconectar"
  no="No, dejarlo"
  onYes={() => void confirmDisconnect()}
  onNo={() => (disconnectQuestion = null)}
/>

<ConfirmDialog
  open={askRestoreConfirm}
  question="¿Sustituir tu recetario actual?"
  detail="Se borrarán las recetas y fotos actuales y se cargarán las de esta copia de seguridad. Esta acción no se puede deshacer."
  yes="Sí, restaurar copia"
  no="No, cancelar"
  onNo={() => (askRestoreConfirm = false)}
  onYes={() => {
    askRestoreConfirm = false;
    void performRestore();
  }}
/>

<style>
  .letter {
    display: flex;
    flex-direction: column;
    gap: 0.7rem;
  }

  .letter > div {
    display: grid;
    /* Con la letra muy grande, las dos opciones pasan a una debajo de otra. */
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 7rem), 1fr));
    gap: 0.6rem;
  }

  .letter button {
    min-block-size: 3.8rem;
    border: 2px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
    color: var(--text-primary);
    font-weight: 700;
    cursor: pointer;
  }

  .letter .big {
    font-size: 1.4rem;
  }

  .letter button[aria-pressed='true'] {
    border-color: var(--color-action);
    background: var(--color-tangerine-soft);
  }

  .how {
    margin: 0;
    padding-inline-start: 1.4rem;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.7rem;
    font-size: 1.1rem;
    /* «cocinametu.es» es más ancho que la pantalla estrecha con la letra al doble. */
    hyphens: auto;
    overflow-wrap: anywhere;
  }

  /* Con la letra grande el botón pasa debajo; si no, el texto queda en una letra por línea. */
  .computer {
    flex-wrap: wrap;
  }

  .computer .row-text {
    flex: 1 1 10rem;
  }

  /* Con la letra al máximo, «Desconectar» no cabe entero en una línea. */
  .computer button {
    max-inline-size: 100%;
    hyphens: auto;
    overflow-wrap: anywhere;
  }

  summary {
    min-block-size: 3rem;
    font-weight: 700;
    cursor: pointer;
  }
</style>
