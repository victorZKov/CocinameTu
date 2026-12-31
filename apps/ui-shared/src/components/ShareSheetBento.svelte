<script lang="ts">
  import { decodeBase64ToBytes, triggerBrowserDownload } from '../browserFiles.js';
  import { prepareCoverForSharing } from '../sharePhoto.js';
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

  type Channel = 'link' | 'qr' | 'file' | 'mailbox';

  const SENDER_STORAGE_KEY = 'cocinametu.share.sender-name';
  const COCINA_MIME_TYPE = 'application/vnd.cocinametu.bundle';

  let dialogEl: HTMLDialogElement | undefined = $state();
  let titleEl: HTMLHeadingElement | undefined = $state();
  let pressedOutside = false;
  let wasOpen = false;

  let channel = $state<Channel | null>(null);
  let senderName = $state('');
  let extraIds = $state<string[]>([]);
  let bundleTitle = $state('');
  let busy = $state(false);
  let errorText = $state<string | null>(null);
  let photosLeftOut = $state(0);

  let publicPreview = $state(false);
  let createdLink = $state<ShareLinkView | null>(null);
  let copiedShareId = $state<string | null>(null);
  let activeLinks = $state<ShareLinkView[]>([]);
  let confirmRevokeId = $state<string | null>(null);

  let qr = $state<OfflineQrView | null>(null);

  let usePassword = $state(false);
  let filePassword = $state('');
  let exportedFile = $state<CocinaFileExport | null>(null);

  let inviteUrl = $state('');
  let mailboxSentCount = $state<number | null>(null);

  let otherRecipes = $derived(
    recipe ? allRecipes.filter((candidate) => candidate.doc.id !== recipe.doc.id) : [],
  );
  let selectedIds = $derived(recipe ? [recipe.doc.id, ...extraIds] : []);
  let isPack = $derived(selectedIds.length > 1);

  const canUseSystemShare =
    typeof navigator !== 'undefined' && typeof navigator.share === 'function';

  $effect(() => {
    if (open && !wasOpen) {
      resetSheet();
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

  function resetSheet(): void {
    channel = null;
    extraIds = [];
    bundleTitle = '';
    busy = false;
    errorText = null;
    photosLeftOut = 0;
    publicPreview = false;
    createdLink = null;
    copiedShareId = null;
    activeLinks = [];
    confirmRevokeId = null;
    qr = null;
    usePassword = false;
    filePassword = '';
    exportedFile = null;
    inviteUrl = '';
    mailboxSentCount = null;
    try {
      senderName = localStorage.getItem(SENDER_STORAGE_KEY) ?? '';
    } catch {
      senderName = '';
    }
  }

  function rememberSender(): void {
    try {
      localStorage.setItem(SENDER_STORAGE_KEY, senderName.trim());
    } catch {
      // Sin almacenamiento local, el nombre se pide de nuevo la próxima vez.
    }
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
        backend.createShareLink({ ...(await buildRequest()), public_preview: publicPreview }),
    );
    if (link) {
      createdLink = link;
      copiedShareId = null;
      await loadActiveLinks();
    }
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
    try {
      await navigator.share({ title: link.label, url: link.share_url });
    } catch {
      // El usuario cerró el menú del sistema sin elegir destino.
    }
  }

  async function revokeLink(shareId: string): Promise<void> {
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
    const file = await run('No se pudo crear el archivo.', async () =>
      backend.exportCocinaFile(
        await buildRequest(),
        usePassword && filePassword.length > 0 ? filePassword : null,
      ),
    );
    if (!file) return;
    exportedFile = file;
    filePassword = '';
    if (file.bytes_b64) {
      triggerBrowserDownload(file.filename, decodeBase64ToBytes(file.bytes_b64), COCINA_MIME_TYPE);
    }
  }

  async function sendToFamilyBook(): Promise<void> {
    const sent = await run(
      'No se pudo enviar. Revisa que el enlace de invitación esté completo y que tengas conexión a internet.',
      async () => {
        let count = 0;
        for (const recipeId of selectedIds) {
          const card = findCard(recipeId);
          if (!card) continue;
          await backend.submitToCollaborativeMailbox(inviteUrl.trim(), card.doc);
          count += 1;
        }
        return count;
      },
    );
    if (sent !== null) {
      mailboxSentCount = sent;
    }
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
          <p class="kicker">Compartir</p>
          <h1 id="share-sheet-title" tabindex="-1" bind:this={titleEl}>
            {isPack ? `${selectedIds.length} recetas` : recipe.doc.title}
          </h1>
        </div>
        <button type="button" class="close-btn" aria-label="Cerrar" onclick={onClose}>✕</button>
      </header>

      {#if channel === null}
        <div class="field">
          <label for="share-sender-name">Tu nombre (opcional)</label>
          <input
            id="share-sender-name"
            type="text"
            bind:value={senderName}
            onblur={rememberSender}
            placeholder="Ej. Abuela Carmen"
            maxlength="60"
            autocomplete="name"
          />
          <p class="hint">Quien la reciba verá «De: {senderName.trim() || 'tu nombre'}».</p>
        </div>

        {#if otherRecipes.length > 0}
          <details class="more-recipes">
            <summary>Añadir más recetas a este envío</summary>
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
            {#if isPack}
              <div class="field">
                <label for="share-pack-title">Nombre del envío (opcional)</label>
                <input
                  id="share-pack-title"
                  type="text"
                  bind:value={bundleTitle}
                  placeholder="Ej. Recetas de Navidad"
                  maxlength="70"
                />
              </div>
            {/if}
          </details>
        {/if}

        <h2 class="section-title">
          {isPack ? '¿Cómo quieres enviarlas?' : '¿Cómo quieres enviarla?'}
        </h2>
        <div class="channel-grid">
          <button
            type="button"
            class="channel-card bento-tangerine"
            onclick={() => openChannel('link')}
          >
            <span class="channel-icon" aria-hidden="true">🔗</span>
            <strong>Enlace</strong>
            <span class="channel-desc">Para enviarlo por WhatsApp, correo o mensaje.</span>
          </button>
          <button
            type="button"
            class="channel-card bento-mint"
            disabled={isPack}
            onclick={() => openChannel('qr')}
          >
            <span class="channel-icon" aria-hidden="true">📱</span>
            <strong>Código QR</strong>
            <span class="channel-desc">
              {isPack
                ? 'Solo sirve para una receta cada vez.'
                : 'Para alguien que está a tu lado. Funciona sin internet.'}
            </span>
          </button>
          <button
            type="button"
            class="channel-card bento-saffron"
            onclick={() => openChannel('file')}
          >
            <span class="channel-icon" aria-hidden="true">📄</span>
            <strong>Archivo</strong>
            <span class="channel-desc">Un archivo para guardar o enviar. No caduca.</span>
          </button>
          <button
            type="button"
            class="channel-card bento-berry"
            onclick={() => openChannel('mailbox')}
          >
            <span class="channel-icon" aria-hidden="true">📖</span>
            <strong>Libro familiar</strong>
            <span class="channel-desc">Para quien está reuniendo recetas en un libro.</span>
          </button>
        </div>

        {#if activeLinks.length > 0}
          <section class="active-links" aria-labelledby="active-links-title">
            <h2 class="section-title" id="active-links-title">
              Enlaces que has creado con esta receta
            </h2>
            <ul>
              {#each activeLinks as link (link.share_id)}
                <li class="link-row">
                  <div class="link-info">
                    <strong>{link.label}</strong>
                    <span>Funciona hasta el {formatDate(link.expires_at_unix)}</span>
                  </div>
                  {#if confirmRevokeId === link.share_id}
                    <div class="row-actions">
                      <span class="confirm-text">Dejará de funcionar. ¿Anular?</span>
                      <button
                        type="button"
                        class="btn-pill btn-primary-berry small"
                        disabled={busy}
                        onclick={() => void revokeLink(link.share_id)}
                      >
                        Sí, anular
                      </button>
                      <button
                        type="button"
                        class="btn-pill btn-neutral small"
                        onclick={() => {
                          confirmRevokeId = null;
                        }}
                      >
                        No
                      </button>
                    </div>
                  {:else}
                    <div class="row-actions">
                      <button
                        type="button"
                        class="btn-pill btn-neutral small"
                        onclick={() => void copyLink(link)}
                      >
                        {copiedShareId === link.share_id ? 'Copiado' : 'Copiar'}
                      </button>
                      {#if link.can_revoke}
                        <button
                          type="button"
                          class="btn-pill btn-neutral small"
                          onclick={() => {
                            confirmRevokeId = link.share_id;
                          }}
                        >
                          Anular enlace
                        </button>
                      {/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
          </section>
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
          ← Otras formas de enviar
        </button>

        {#if channel === 'link'}
          {#if createdLink}
            <h2 class="panel-title">Enlace listo</h2>
            <p class="link-box">{createdLink.share_url}</p>
            <div class="panel-actions">
              <button
                type="button"
                class="btn-pill btn-primary-tangerine"
                onclick={() => createdLink && void copyLink(createdLink)}
              >
                {copiedShareId === createdLink.share_id ? 'Copiado' : 'Copiar enlace'}
              </button>
              {#if canUseSystemShare}
                <button
                  type="button"
                  class="btn-pill btn-neutral"
                  onclick={() => createdLink && void shareWithSystemMenu(createdLink)}
                >
                  Enviar…
                </button>
              {/if}
            </div>
            <p class="hint">
              Funciona hasta el {formatDate(createdLink.expires_at_unix)}. Si quieres que deje de
              funcionar antes, vuelve a «Compartir» y pulsa «Anular enlace».
            </p>
          {:else}
            <h2 class="panel-title">Enviar con un enlace</h2>
            <p class="lead">
              Se crea un enlace que solo puede abrir quien lo reciba. Funciona durante unos tres
              meses y puedes anularlo antes.
            </p>
            <label class="switch-row">
              <input type="checkbox" role="switch" bind:checked={publicPreview} />
              <span>
                <strong>Mostrar el nombre del plato en la vista previa del chat</strong>
                <small>
                  {publicPreview
                    ? 'El nombre se verá en el chat antes de abrir el enlace.'
                    : 'El chat mostrará un aviso general, sin decir qué receta es.'}
                </small>
              </span>
            </label>
            <button
              type="button"
              class="btn-pill btn-primary-tangerine"
              disabled={busy}
              onclick={() => void createLink()}
            >
              {busy ? 'Creando enlace…' : 'Crear enlace'}
            </button>
          {/if}
        {:else if channel === 'qr'}
          {#if qr?.fits}
            <h2 class="panel-title">Enseña este código</h2>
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
              <li>Toca «Importar recetas» y después «Escanear un código».</li>
              <li>Apunta la cámara a esta pantalla.</li>
            </ol>
            <p class="hint">
              La receta pasa de una pantalla a otra sin internet. La foto no se incluye.
            </p>
          {:else if qr}
            <h2 class="panel-title">Esta receta no cabe en un código QR</h2>
            <p class="lead">Es demasiado larga. Puedes enviarla de otra forma:</p>
            <div class="panel-actions">
              <button
                type="button"
                class="btn-pill btn-primary-tangerine"
                onclick={() => openChannel('link')}
              >
                Enviar con un enlace
              </button>
              <button
                type="button"
                class="btn-pill btn-neutral"
                onclick={() => openChannel('file')}
              >
                Enviar como archivo
              </button>
            </div>
          {:else if busy}
            <p class="lead" role="status">Generando el código…</p>
          {/if}
        {:else if channel === 'file'}
          {#if exportedFile}
            <h2 class="panel-title">Archivo creado</h2>
            <p class="lead">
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
              Quien lo reciba lo abre en CocinameTu desde «Importar recetas».
            </p>
            <button type="button" class="btn-pill btn-primary-tangerine" onclick={onClose}>
              Listo
            </button>
          {:else}
            <h2 class="panel-title">Guardar como archivo</h2>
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
              disabled={busy || (usePassword && filePassword.length === 0)}
              onclick={() => void saveFile()}
            >
              {busy ? 'Creando archivo…' : 'Guardar archivo'}
            </button>
          {/if}
        {:else}
          {#if mailboxSentCount !== null}
            <h2 class="panel-title">
              {mailboxSentCount === 1 ? 'Receta enviada' : `${mailboxSentCount} recetas enviadas`}
            </h2>
            <p class="lead">
              Quien organiza el libro la recibirá la próxima vez que abra CocinameTu.
            </p>
            <button type="button" class="btn-pill btn-primary-tangerine" onclick={onClose}>
              Listo
            </button>
          {:else}
            <h2 class="panel-title">Enviar a un libro familiar</h2>
            <p class="lead">
              Si alguien de la familia está reuniendo recetas para un libro, te habrá enviado un
              enlace de invitación. Pégalo aquí.
            </p>
            <div class="field">
              <label for="share-invite-url">Enlace de invitación</label>
              <input
                id="share-invite-url"
                type="url"
                bind:value={inviteUrl}
                placeholder="https://cocinametu.es/m/…"
                autocomplete="off"
              />
            </div>
            <button
              type="button"
              class="btn-pill btn-primary-tangerine"
              disabled={busy || inviteUrl.trim().length === 0}
              onclick={() => void sendToFamilyBook()}
            >
              {#if busy}
                Enviando…
              {:else}
                {isPack ? 'Enviar recetas al libro' : 'Enviar receta al libro'}
              {/if}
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

  .section-title {
    font-size: 1rem;
    font-weight: 800;
    margin: 0;
  }

  .panel-title {
    font-size: 1.15rem;
    margin: 0;
  }

  .channel-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.7rem;
  }

  .channel-card {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.25rem;
    text-align: start;
    border-width: 1px;
    border-style: solid;
    border-radius: var(--radius-md);
    padding: 0.9rem;
    min-block-size: 7.5rem;
    cursor: pointer;
    color: var(--text-primary);
    font: inherit;
  }

  .channel-card:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .channel-card strong {
    font-size: 1.05rem;
  }

  .channel-icon {
    font-size: 1.4rem;
    line-height: 1;
  }

  .channel-desc {
    font-size: 0.85rem;
    color: var(--text-secondary);
    line-height: 1.35;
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

  .link-box,
  .path-text {
    font-family: var(--font-mono);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
    user-select: all;
  }

  .link-box {
    margin: 0;
    border: 1.5px dashed var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
    padding: 0.75rem 0.85rem;
    max-block-size: 6.5rem;
    overflow-y: auto;
  }

  .switch-row {
    display: flex;
    align-items: flex-start;
    gap: 0.7rem;
    cursor: pointer;
    min-block-size: var(--target-min);
  }

  .switch-row input {
    flex: none;
    inline-size: 1.35rem;
    block-size: 1.35rem;
    margin-block-start: 0.15rem;
    accent-color: var(--color-tangerine);
  }

  .switch-row span {
    display: flex;
    flex-direction: column;
    gap: 0.15rem;
  }

  .switch-row small {
    font-size: 0.85rem;
    color: var(--text-secondary);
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
