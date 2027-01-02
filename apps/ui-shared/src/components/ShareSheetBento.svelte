<script lang="ts">
  import { tick } from 'svelte';
  import { deliverFile } from '../browserFiles.js';
  import { prepareCoverForSharing } from '../sharePhoto.js';
  import Icon from './Icon.svelte';
  import { readSenderName, saveSenderName } from '../senderName.js';
  import { userMessage } from '../userMessage.js';
  import type {
    CocinaFileExport,
    OfflineQrView,
    RecetarioBackend,
    RecipeCardItem,
    ShareLinkView,
    ShareRequest,
  } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    open: boolean;
    /** Receta desde la que se abre la hoja. */
    recipe: RecipeCardItem | null;
    /** Recetario completo, para añadir más recetas al mismo envío. */
    allRecipes: RecipeCardItem[];
    onClose: () => void;
    onNotify?: (message: string) => void;
  }

  let { backend, open, recipe, allRecipes, onClose, onNotify }: Props = $props();

  type Channel = 'link' | 'qr' | 'file';

  const COCINA_MIME_TYPE = 'application/vnd.cocinametu.bundle';

  let dialogEl: HTMLDialogElement | undefined = $state();
  let titleEl: HTMLHeadingElement | undefined = $state();
  let previousLinksEl: HTMLElement | undefined = $state();
  let pressedOutside = false;
  let wasOpen = false;

  let channel = $state<Channel | null>(null);
  let senderName = $state('');
  let extraIds = $state<string[]>([]);
  let bundleTitle = $state('');
  let busy = $state(false);
  let errorText = $state<string | null>(null);
  let photosLeftOut = $state(0);

  let createdLink = $state<ShareLinkView | null>(null);
  let copiedShareId = $state<string | null>(null);
  let activeLinks = $state<ShareLinkView[]>([]);
  let confirmRevokeId = $state<string | null>(null);
  let linksForgotten = $state(false);

  let qr = $state<OfflineQrView | null>(null);

  let usePassword = $state(false);
  let filePassword = $state('');
  let exportedFile = $state<CocinaFileExport | null>(null);

  let otherRecipes = $derived(
    recipe ? allRecipes.filter((candidate) => candidate.doc.id !== recipe.doc.id) : [],
  );
  let selectedIds = $derived(recipe ? [recipe.doc.id, ...extraIds] : []);
  let isPack = $derived(selectedIds.length > 1);

  let canUseSystemShare = $derived(
    Boolean(backend.shareText) ||
    (typeof navigator !== 'undefined' && typeof navigator.share === 'function'),
  );

  $effect(() => {
    if (open && !wasOpen) {
      resetSheet();
      linksForgotten = backend.forgetsShareLinksOnClose?.() ?? false;
      void loadActiveLinks();
    }
    wasOpen = open;
  });

  $effect(() => {
    if (!dialogEl) return;
    if (open && !dialogEl.open) {
      dialogEl.showModal();
      // El foco inicial va al título: así se anuncia la ventana y no queda marcado «Cerrar».
      titleEl?.focus();
    } else if (!open && dialogEl.open) {
      dialogEl.close();
    }
  });

  let panel = $derived.by(() => {
    if (channel === null) return 'menu';
    if (channel === 'link') return createdLink ? 'link-ready' : busy ? 'link-busy' : 'link-failed';
    if (channel === 'qr') return qr ? `qr-${qr.fits}` : 'qr-busy';
    return exportedFile ? 'file-done' : 'file-form';
  });
  let focusedPanel = '';
  /** Opción de la lista desde la que se abrió el panel: «Volver» devuelve el foco allí. */
  let openedFrom: Channel | null = null;

  // Al cambiar de panel desaparece el control que tenía el foco.
  $effect(() => {
    const next = panel;
    if (!open) {
      focusedPanel = '';
      return;
    }
    if (focusedPanel !== '' && next !== focusedPanel) void tick().then(focusPanel);
    focusedPanel = next;
  });

  let progressText = $derived.by(() => {
    if (!busy) return '';
    if (panel === 'link-busy') return 'Preparando el envío…';
    if (panel === 'qr-busy') return 'Preparando el código…';
    return panel === 'file-form' ? 'Creando archivo…' : '';
  });
  let announced = $state('');

  // El texto se escribe un momento después, cuando la región ya está en la ventana abierta. El
  // resultado no se repite aquí: lo anuncia el foco en su encabezado.
  $effect(() => {
    const text = progressText;
    const timer = setTimeout(() => (announced = text), 100);
    return () => clearTimeout(timer);
  });

  function focusPanel(): void {
    if (!open || !dialogEl?.open) return;
    const selector = channel === null ? `[data-opens="${openedFrom}"]` : 'h2.panel-title';
    (dialogEl.querySelector<HTMLElement>(selector) ?? titleEl)?.focus();
  }

  function resetSheet(): void {
    channel = null;
    extraIds = [];
    bundleTitle = '';
    busy = false;
    errorText = null;
    photosLeftOut = 0;
    createdLink = null;
    copiedShareId = null;
    activeLinks = [];
    confirmRevokeId = null;
    qr = null;
    usePassword = false;
    filePassword = '';
    exportedFile = null;
    senderName = readSenderName();
  }

  function rememberSender(): void {
    saveSenderName(senderName);
  }

  function isOutsideRect(e: PointerEvent, el: HTMLDialogElement): boolean {
    const r = el.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  }

  function toggleExtra(recipeId: string): void {
    extraIds = extraIds.includes(recipeId)
      ? extraIds.filter((id) => id !== recipeId)
      : [...extraIds, recipeId];
  }

  function findCard(recipeId: string): RecipeCardItem | undefined {
    if (recipe && recipe.doc.id === recipeId) return recipe;
    return allRecipes.find((candidate) => candidate.doc.id === recipeId);
  }

  function formatDate(unixSeconds: number): string {
    return new Date(unixSeconds * 1000).toLocaleDateString('es-ES', {
      day: 'numeric',
      month: 'long',
      year: 'numeric',
    });
  }

  /** Reúne las recetas elegidas y reduce sus fotos para el envío. */
  async function buildRequest(): Promise<ShareRequest> {
    const covers: Record<string, string> = {};
    let leftOut = 0;
    for (const recipeId of selectedIds) {
      const original = findCard(recipeId)?.cover_data_url;
      if (!original) continue;
      const reduced = await prepareCoverForSharing(original);
      if (reduced) {
        covers[recipeId] = reduced;
      } else {
        leftOut += 1;
      }
    }
    photosLeftOut = leftOut;
    return {
      recipe_ids: selectedIds,
      bundle_title: isPack ? bundleTitle.trim() || null : null,
      shared_by: senderName.trim() || null,
      covers,
    };
  }

  async function run<T>(fallback: string, action: () => Promise<T>): Promise<T | null> {
    busy = true;
    errorText = null;
    try {
      return await action();
    } catch (err) {
      errorText = userMessage(err, fallback);
      return null;
    } finally {
      busy = false;
    }
  }

  function openChannel(next: Channel): void {
    rememberSender();
    errorText = null;
    // Desde otro panel («muy larga para un código») se conserva el origen.
    if (channel === null) openedFrom = next;
    channel = next;
    if (next === 'qr') {
      void loadQr();
    }
  }

  async function loadActiveLinks(): Promise<void> {
    if (!recipe) return;
    try {
      activeLinks = await backend.listShareLinks(recipe.doc.id);
    } catch {
      activeLinks = [];
    }
  }

  async function createLink(): Promise<void> {
    const link = await run(
      'No se pudo crear el enlace. Comprueba la conexión a internet e inténtalo de nuevo.',
      async () =>
        backend.createShareLink({ ...(await buildRequest()), public_preview: false }),
    );
    if (link) {
      createdLink = link;
      copiedShareId = null;
      await loadActiveLinks();
      // En la app se abre directamente WhatsApp, correo…; el navegador exige otro toque.
      if (backend.shareText) await shareWithSystemMenu(link);
    }
  }

  /** Botón principal: prepara el enlace y abre el menú para enviarlo. */
  function sendNow(): void {
    openChannel('link');
    void createLink();
  }

  async function copyLink(link: ShareLinkView): Promise<void> {
    try {
      await navigator.clipboard.writeText(link.share_url);
      copiedShareId = link.share_id;
      onNotify?.('Enlace copiado');
    } catch {
      errorText = 'No se pudo copiar el enlace. Selecciónalo y cópialo a mano.';
    }
  }

  async function shareWithSystemMenu(link: ShareLinkView): Promise<void> {
    const text = `Te mando una receta: ${link.share_url}`;
    if (backend.shareText) {
      const send = backend.shareText.bind(backend);
      await run('No se ha podido abrir el menú para enviar.', () => send(text));
      return;
    }
    try {
      await navigator.share({ text });
    } catch {
      // El usuario cerró el menú del sistema sin elegir destino.
    }
  }

  /** Enfoca el botón de una fila de envíos anteriores cuando ya está en la página. */
  async function focusRow(action: 'revoke' | 'keep', shareId: string): Promise<void> {
    await tick();
    dialogEl
      ?.querySelector<HTMLButtonElement>(`[data-${action}="${CSS.escape(shareId)}"]`)
      ?.focus();
  }

  function askRevoke(shareId: string): void {
    confirmRevokeId = shareId;
    void focusRow('keep', shareId);
  }

  function cancelRevoke(shareId: string): void {
    confirmRevokeId = null;
    void focusRow('revoke', shareId);
  }

  async function revokeLink(shareId: string): Promise<void> {
    if (busy) return;
    const revoked = await run(
      'No se pudo anular el enlace. Inténtalo de nuevo con conexión a internet.',
      async () => {
        await backend.revokeShareLink(shareId);
        return true;
      },
    );
    confirmRevokeId = null;
    if (revoked) {
      if (createdLink?.share_id === shareId) {
        createdLink = null;
      }
      await loadActiveLinks();
      onNotify?.('Enlace anulado: ya no funciona');
      await tick();
      (previousLinksEl?.isConnected ? previousLinksEl : titleEl)?.focus();
    } else {
      void focusRow('revoke', shareId);
    }
  }

  async function loadQr(): Promise<void> {
    if (!recipe) return;
    const recipeId = recipe.doc.id;
    qr = null;
    qr = await run('No se pudo generar el código QR.', () =>
      backend.encodeOfflineQr(recipeId, senderName.trim() || null),
    );
  }

  async function saveFile(): Promise<void> {
    if (busy) return;
    const file = await run('No se pudo crear el archivo.', async () =>
      backend.exportCocinaFile(
        await buildRequest(),
        usePassword && filePassword.length > 0 ? filePassword : null,
      ),
    );
    if (!file) return;
    filePassword = '';
    if (file.bytes_b64) {
      const { filename, bytes_b64: bytes } = file;
      const delivery = await run('No se ha podido guardar el archivo.', () =>
        deliverFile(backend, filename, bytes, COCINA_MIME_TYPE),
      );
      if (!delivery || !delivery.saved) return;
      exportedFile = {
        ...file,
        saved_path: delivery.savedPath ?? file.saved_path,
      };
      return;
    }
    exportedFile = file;
  }

</script>

<dialog
  bind:this={dialogEl}
  class="bento-dialog share-sheet"
  aria-labelledby="share-sheet-title"
  onclose={() => {
    if (dialogEl) dialogEl.returnValue = '';
    onClose();
  }}
  onpointerdown={(e) => {
    if (dialogEl) pressedOutside = isOutsideRect(e, dialogEl);
  }}
  onpointerup={(e) => {
    if (dialogEl && pressedOutside && isOutsideRect(e, dialogEl)) {
      dialogEl.close();
    }
    pressedOutside = false;
  }}
>
  {#if recipe}
    <div class="sheet-inner">
      <header class="sheet-head">
        <div>
          <p class="kicker">Enviar</p>
          <h1 id="share-sheet-title" tabindex="-1" bind:this={titleEl}>
            {isPack ? `${selectedIds.length} recetas` : recipe.doc.title}
          </h1>
        </div>
        <button type="button" class="close-btn" aria-label="Cerrar" onclick={onClose}>✕</button>
      </header>

      {#if linksForgotten && (channel === null || channel === 'link' || (channel === 'qr' && qr && !qr.fits))}
        <p class="hint">
          Si envías un enlace y después cierras o recargas esta página, ya no podrás hacer que deje de
          verse desde aquí.
        </p>
      {/if}

      {#if channel === null}
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          data-opens="link"
          onclick={sendNow}
        >
          <Icon name="send" />
          Enviar por WhatsApp o correo
        </button>
        <p class="hint">Quien la reciba puede verla sin instalar nada.</p>

        <ul class="rows">
          {#if !isPack}
            <li>
              <button type="button" class="row" data-opens="qr" onclick={() => openChannel('qr')}>
                <span class="row-icon"><Icon name="code" /></span>
                <span class="row-text">
                  <strong>Pasarla a alguien que está aquí</strong>
                  <small>Le enseñas un código en la pantalla</small>
                </span>
              </button>
            </li>
          {/if}
          <li>
            <button type="button" class="row" data-opens="file" onclick={() => openChannel('file')}>
              <span class="row-icon"><Icon name="copy" /></span>
              <span class="row-text">
                <strong>Guardarla en un archivo</strong>
                <small>Para llevarla en una memoria USB</small>
              </span>
            </button>
          </li>
        </ul>

        <details class="more-recipes">
          <summary>Poner mi nombre o añadir más recetas</summary>
          <div class="field">
            <label for="share-sender-name">Tu nombre</label>
            <input
              id="share-sender-name"
              type="text"
              bind:value={senderName}
              onblur={rememberSender}
              maxlength="60"
              autocomplete="name"
            />
            <p class="hint">Para que sepan quién la envía.</p>
          </div>
          {#if otherRecipes.length > 0}
            <p><strong>Enviar también:</strong></p>
            <ul class="recipe-checks">
              {#each otherRecipes as other (other.doc.id)}
                <li>
                  <label>
                    <input
                      type="checkbox"
                      checked={extraIds.includes(other.doc.id)}
                      onchange={() => toggleExtra(other.doc.id)}
                    />
                    <span>{other.doc.title}</span>
                  </label>
                </li>
              {/each}
            </ul>
          {/if}
        </details>

        {#if activeLinks.length > 0}
          <details class="active-links">
            <summary bind:this={previousLinksEl}>Envíos anteriores de esta receta</summary>
            <ul>
              {#each activeLinks as link (link.share_id)}
                <li class="link-row">
                  <div class="link-info">
                    <strong id="share-label-{link.share_id}">{link.label}</strong>
                    <span>Se puede ver hasta el {formatDate(link.expires_at_unix)}</span>
                  </div>
                  {#if confirmRevokeId === link.share_id}
                    <div class="row-actions" role="group" aria-labelledby="revoke-question-{link.share_id}">
                      <span id="revoke-question-{link.share_id}" class="confirm-text">
                        Ya no podrán verla. ¿Seguro?
                      </span>
                      <button
                        type="button"
                        class="btn-pill btn-primary-berry small"
                        aria-disabled={busy}
                        aria-describedby="share-label-{link.share_id}"
                        onclick={() => void revokeLink(link.share_id)}
                      >
                        Sí
                      </button>
                      <button
                        type="button"
                        class="btn-pill btn-neutral small"
                        data-keep={link.share_id}
                        aria-describedby="share-label-{link.share_id}"
                        onclick={() => cancelRevoke(link.share_id)}
                      >
                        No
                      </button>
                    </div>
                  {:else}
                    <div class="row-actions">
                      <button
                        type="button"
                        class="btn-pill btn-neutral small"
                        aria-describedby="share-label-{link.share_id}"
                        onclick={() => void copyLink(link)}
                      >
                        {copiedShareId === link.share_id ? 'Copiado' : 'Copiar'}
                      </button>
                      {#if link.can_revoke}
                        <button
                          type="button"
                          class="btn-pill btn-neutral small"
                          data-revoke={link.share_id}
                          aria-describedby="share-label-{link.share_id}"
                          onclick={() => askRevoke(link.share_id)}
                        >
                          Que deje de verse
                        </button>
                      {/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
          </details>
        {/if}
      {:else}
        <button
          type="button"
          class="back-link"
          onclick={() => {
            channel = null;
            errorText = null;
          }}
        >
          ← Volver
        </button>

        {#if channel === 'link'}
          {#if createdLink}
            <h2 class="panel-title" tabindex="-1" aria-describedby="share-link-expiry">Lista para enviar</h2>
            {#if !canUseSystemShare}
              <p>Copia el enlace y pégalo en WhatsApp o en un correo.</p>
            {/if}
            {#if canUseSystemShare}
              <button
                type="button"
                class="btn-pill btn-primary-tangerine main-action"
                onclick={() => createdLink && void shareWithSystemMenu(createdLink)}
              >
                Elegir a quién enviarla
              </button>
            {/if}
            <button
              type="button"
              class="btn-pill main-action {canUseSystemShare ? 'btn-neutral' : 'btn-primary-tangerine'}"
              onclick={() => createdLink && void copyLink(createdLink)}
            >
              {copiedShareId === createdLink.share_id ? 'Copiado. Pégalo en el mensaje' : 'Copiar el enlace'}
            </button>
            <p class="hint" id="share-link-expiry">
              Se puede ver hasta el {formatDate(createdLink.expires_at_unix)}.
            </p>
          {:else if busy}
            <p class="lead">Preparando el envío…</p>
          {:else}
            <button
              type="button"
              class="btn-pill btn-primary-tangerine main-action"
              onclick={() => void createLink()}
            >
              Probar otra vez
            </button>
          {/if}
        {:else if channel === 'qr'}
          {#if qr?.fits}
            <h2 class="panel-title" tabindex="-1">Enseña este código</h2>
            <div class="qr-frame">
              <svg
                viewBox="0 0 {qr.view_box_size} {qr.view_box_size}"
                shape-rendering="crispEdges"
                role="img"
                aria-label="Código QR con la receta"
              >
                <rect width="100%" height="100%" fill="#FFFFFF" />
                <path d={qr.path_d} fill="#1E1916" />
              </svg>
            </div>
            <ol class="steps">
              <li>La otra persona abre CocinameTu en su móvil.</li>
              <li>Toca «Me la han enviado» y después «Leer un código».</li>
              <li>Apunta la cámara a esta pantalla. Puede que tenga que hacer una foto.</li>
            </ol>
            <p class="hint">
              Si no ve «Leer un código», vuelve atrás y envíasela por WhatsApp o correo.
            </p>
            <p class="hint">
              La receta pasa de una pantalla a otra sin internet. La foto no se incluye.
            </p>
          {:else if qr}
            <h2 class="panel-title" tabindex="-1">Esta receta es muy larga para un código</h2>
            <p class="lead">Puedes enviarla de otra forma:</p>
            <div class="panel-actions">
              <button
                type="button"
                class="btn-pill btn-primary-tangerine"
                onclick={sendNow}
              >
                Enviar por WhatsApp o correo
              </button>
              <button
                type="button"
                class="btn-pill btn-neutral"
                onclick={() => openChannel('file')}
              >
                Guardarla en un archivo
              </button>
            </div>
          {:else if busy}
            <p class="lead">Preparando el código…</p>
          {/if}
        {:else if channel === 'file'}
          {#if exportedFile}
            <h2 class="panel-title" tabindex="-1" aria-describedby="share-file-place">Archivo creado</h2>
            <p class="lead" id="share-file-place">
              {#if exportedFile.saved_path}
                Está guardado en: <span class="path-text">{exportedFile.saved_path}</span>
              {:else}
                Se ha descargado con el nombre «{exportedFile.filename}».
              {/if}
            </p>
            {#if exportedFile.password_protected}
              <p class="hint">Recuerda decirle la contraseña a quien lo reciba.</p>
            {/if}
            <p class="hint">
              Quien lo reciba lo abre en CocinameTu en «Me la han enviado».
            </p>
            <button type="button" class="btn-pill btn-primary-tangerine" onclick={onClose}>
              Listo
            </button>
          {:else}
            <h2 class="panel-title" tabindex="-1">Guardar como archivo</h2>
            <p class="lead">
              Se crea un archivo con {isPack ? 'las recetas y sus fotos' : 'la receta y su foto'}.
              Puedes enviarlo por correo, AirDrop o en una memoria USB, y no caduca.
            </p>
            <label class="switch-row">
              <input type="checkbox" role="switch" bind:checked={usePassword} />
              <span>
                <strong>Proteger con contraseña</strong>
                <small>Solo podrá abrirlo quien sepa la contraseña.</small>
              </span>
            </label>
            {#if usePassword}
              <div class="field">
                <label for="share-file-password">Contraseña</label>
                <input
                  id="share-file-password"
                  type="password"
                  bind:value={filePassword}
                  autocomplete="new-password"
                />
              </div>
            {/if}
            <button
              type="button"
              class="btn-pill btn-primary-tangerine"
              disabled={!busy && usePassword && filePassword.length === 0}
              aria-disabled={busy}
              onclick={() => void saveFile()}
            >
              {busy ? 'Creando archivo…' : 'Guardar archivo'}
            </button>
          {/if}
        {/if}

        {#if photosLeftOut > 0 && (createdLink || exportedFile)}
          <p class="hint">
            {photosLeftOut === 1
              ? 'Una foto no se ha podido incluir.'
              : `${photosLeftOut} fotos no se han podido incluir.`}
          </p>
        {/if}
      {/if}

      <p class="visually-hidden" role="status">{announced}</p>

      {#if errorText}
        <p class="error-text" role="alert">{errorText}</p>
      {/if}
    </div>
  {/if}
</dialog>

<style>
  dialog.share-sheet[open] .sheet-inner {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  /* En pantallas estrechas la hoja se apoya en el borde inferior. */
  @media (max-width: 640px) {
    dialog.share-sheet {
      inline-size: 100dvw;
      max-inline-size: 100dvw;
      margin-block-end: 0;
      border-end-start-radius: 0;
      border-end-end-radius: 0;
    }
  }

  .sheet-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 0.75rem;
  }

  .kicker {
    font-size: 0.8rem;
    font-weight: 800;
    color: var(--color-tangerine-ink);
    text-transform: uppercase;
    letter-spacing: 0.04em;
    margin: 0;
  }

  .sheet-head h1:focus {
    outline: none;
  }

  .sheet-head h1 {
    font-size: 1.35rem;
    line-height: 1.2;
    margin: 0;
    overflow-wrap: anywhere;
  }

  .close-btn {
    flex: none;
    border: 0;
    border-radius: var(--radius-pill);
    background: var(--bg-canvas);
    inline-size: 48px;
    block-size: 48px;
    cursor: pointer;
    font-weight: 800;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .field label {
    font-size: 0.85rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .field input {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
    padding: 0.65rem 0.85rem;
    color: var(--text-primary);
    min-block-size: var(--target-min);
  }

  .hint {
    font-size: 0.85rem;
    color: var(--text-secondary);
    margin: 0;
  }

  .lead {
    margin: 0;
    line-height: 1.45;
  }

  .more-recipes {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 0.35rem 0.85rem;
    background: var(--bg-card);
  }

  .more-recipes summary {
    cursor: pointer;
    font-weight: 700;
    min-block-size: var(--target-min);
    display: flex;
    align-items: center;
  }

  .more-recipes[open] {
    padding-block-end: 0.85rem;
  }

  .recipe-checks {
    list-style: none;
    padding: 0;
    margin: 0 0 0.75rem;
    max-block-size: 11rem;
    overflow-y: auto;
  }

  .recipe-checks label {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    min-block-size: var(--target-min);
    cursor: pointer;
  }

  .recipe-checks input {
    inline-size: 1.25rem;
    block-size: 1.25rem;
    accent-color: var(--color-tangerine);
  }

  .panel-title {
    font-size: 1.15rem;
    margin: 0;
  }

  /* `aria-disabled` y no `disabled` mientras se espera: un botón desactivado pierde el foco. */
  button[aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .active-links {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .active-links ul {
    list-style: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .link-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 0.6rem 0.85rem;
    background: var(--bg-card);
  }

  .link-info {
    display: flex;
    flex-direction: column;
    min-inline-size: 0;
  }

  .link-info strong {
    overflow-wrap: anywhere;
  }

  .link-info span,
  .confirm-text {
    font-size: 0.85rem;
    color: var(--text-secondary);
  }

  .row-actions,
  .panel-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }

  .btn-pill.small {
    min-block-size: var(--target-min);
    padding-inline: 0.9rem;
    font-size: 0.88rem;
    box-shadow: none;
  }

  .back-link {
    align-self: flex-start;
    border: 0;
    background: none;
    color: var(--color-tangerine-ink);
    font: inherit;
    font-weight: 700;
    cursor: pointer;
    min-block-size: var(--target-min);
    padding: 0;
  }

  .path-text {
    font-family: var(--font-mono);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
    user-select: all;
  }


  .qr-frame {
    align-self: center;
    inline-size: min(100%, 320px);
    background: #ffffff;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 0.75rem;
  }

  .qr-frame svg {
    display: block;
    inline-size: 100%;
    block-size: auto;
  }

  .steps {
    margin: 0;
    padding-inline-start: 1.25rem;
    line-height: 1.5;
  }

  .error-text {
    margin: 0;
    border-radius: var(--radius-md);
    background: var(--color-berry-soft);
    color: var(--color-berry-ink);
    padding: 0.65rem 0.85rem;
    font-weight: 700;
  }
</style>
