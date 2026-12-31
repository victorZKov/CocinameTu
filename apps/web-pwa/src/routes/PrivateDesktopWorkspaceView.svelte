<script lang="ts">
  import {
    ActiveCookingView,
    BookStudioView,
    CaptureRecipeDialog,
    NaturalSearchBar,
    RecipeBentoCard,
    RecipeDetailView,
    type BackupStatusView,
    type BookChapterView,
    type BookPreviewState,
    type NutritionPerServingView,
    type PrintQuoteView,
    type RecipeCardItem,
    type ScaledRecipe,
    type SearchDetectedFilters,
    type SubstitutionGoal,
    type VariantSuggestionItem,
  } from '@recetario/ui-shared';
  import type { WebPersistenceMode } from '../deviceVault.js';
  import type { WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    onNavigateLanding: () => void;
    onOpenMailboxRoute: (inviteUrl: string) => void;
    onOpenShareRoute: (shareUrl: string) => void;
  }

  let {
    backend,
    onNavigateLanding,
    onOpenMailboxRoute,
    onOpenShareRoute,
  }: Props = $props();

  let recipes = $state<RecipeCardItem[]>([]);
  let visibleRecipes = $state<RecipeCardItem[]>([]);
  let searchQuery = $state('');
  let detectedFilters = $state<SearchDetectedFilters | null>(null);
  let searchElapsedMs = $state<number | null>(null);

  let selectedRecipe = $state<RecipeCardItem | null>(null);
  let scaledRecipe = $state<ScaledRecipe | null>(null);
  let nutritionView = $state<NutritionPerServingView | null>(null);
  let selectedVariantGoal = $state<SubstitutionGoal | null>(null);
  let variantSuggestions = $state<VariantSuggestionItem[]>([]);
  let shareLinkUrl = $state<string | null>(null);
  let cookingModeActive = $state(false);

  let captureOpen = $state(false);
  let captureMode = $state<'ocr' | 'url' | 'manual'>('ocr');
  let captureBusy = $state(false);

  let persistenceMode = $state<WebPersistenceMode>('ephemeral_ram');
  let linkedInfo = $state<{ channelId: string | null; deviceLabel: string | null; lastSeq: number }>({
    channelId: null,
    deviceLabel: null,
    lastSeq: 0,
  });
  let backupStatus = $state<BackupStatusView | null>(null);
  let mailboxInviteUrl = $state<string | null>(null);
  let mailboxBoxName = $state('familia-domingo');
  let toastMessage = $state<string | null>(null);

  // Selector de columna visible en pantallas pequeñas (< 900px)
  let mobileSection = $state<'recipes' | 'studio' | 'session'>('recipes');

  let bookPreview = $state<BookPreviewState>({
    title: 'Las Recetas de Nuestra Familia',
    subtitle: 'Edición cocinametu.es',
    dedication: 'Para que cada receta manuscrita siga viva en la mesa.',
    binding_type: 'hardcover',
    trim_size: 'editorial_170x240',
    paper_ppi: 400,
    template_style: 'classic_family',
    estimated_pages: 24,
    spine_width_mm: 4.0,
    gutter_mm: 22.0,
    chapters: [],
    audited_photos: 0,
    minimum_observed_dpi: 300,
    all_photos_pass_dpi: true,
    dpi_warnings: [],
  });
  let printQuote = $state<PrintQuoteView | null>(null);
  let quotingPrint = $state(false);
  let exportingBackup = $state(false);

  function notify(msg: string): void {
    toastMessage = msg;
    setTimeout(() => {
      if (toastMessage === msg) toastMessage = null;
    }, 4500);
  }

  async function selectRecipeItem(item: RecipeCardItem): Promise<void> {
    selectedRecipe = item;
    selectedVariantGoal = null;
    variantSuggestions = [];
    shareLinkUrl = null;
    const [sc, nut] = await Promise.all([
      backend.scaleRecipe(item.doc, item.doc.servings_base),
      backend.analyzeNutrition(item.doc),
    ]);
    scaledRecipe = sc;
    nutritionView = nut;
  }

  async function refreshWorkspace(): Promise<void> {
    const list = await backend.listRecipes();
    recipes = list;
    visibleRecipes = list;
    linkedInfo = backend.getLinkedSessionInfo();
    persistenceMode = backend.getPersistenceMode();
    backupStatus = await backend.getBackupStatus();
    bookPreview = await backend.previewBookStudio({
      title: bookPreview.title,
      subtitle: bookPreview.subtitle,
      dedication: bookPreview.dedication,
      binding_type: bookPreview.binding_type,
      trim_size: bookPreview.trim_size,
      paper_ppi: bookPreview.paper_ppi,
      template_style: bookPreview.template_style,
    });
    const first = list[0];
    if (!selectedRecipe && first) {
      await selectRecipeItem(first);
    }
  }

  $effect(() => {
    void refreshWorkspace();
  });

  async function handleSearch(nextQuery: string): Promise<void> {
    searchQuery = nextQuery;
    if (!nextQuery.trim()) {
      visibleRecipes = recipes;
      detectedFilters = null;
      searchElapsedMs = null;
      return;
    }
    const res = await backend.searchHybrid(nextQuery);
    visibleRecipes = res.items;
    detectedFilters = res.detected_filters;
    searchElapsedMs = res.elapsed_ms;
  }

  async function handleSyncPull(): Promise<void> {
    const res = await backend.pullEncryptedSyncDeltas();
    if (res.revoked) {
      onNavigateLanding();
      return;
    }
    await refreshWorkspace();
    notify(
      res.appliedDeltas > 0
        ? `Aplicados ${res.appliedDeltas} deltas cifrados E2EE.`
        : 'Canal E2EE al día (sin deltas pendientes).',
    );
  }

  async function handlePersistenceChange(mode: WebPersistenceMode): Promise<void> {
    persistenceMode = mode;
    await backend.setPersistenceMode(mode);
    backupStatus = await backend.getBackupStatus();
    notify(
      mode === 'remember_encrypted'
        ? 'Persistencia cifrada en OPFS/IndexedDB activada en este equipo.'
        : 'Modo efímero en RAM activado (borrado zeroize al cerrar).',
    );
  }

  async function handleLogoutAndWipe(): Promise<void> {
    await backend.logoutAndWipeLocalData();
    try {
      await fetch('/v1/web/logout', { method: 'POST' });
    } catch {
      // Ignorar si estamos offline
    }
    onNavigateLanding();
  }

  async function handleCreateMailbox(): Promise<void> {
    const url = await backend.createCollaborativeMailbox(mailboxBoxName || 'libro-familiar');
    mailboxInviteUrl = url;
    backupStatus = await backend.getBackupStatus();
    notify('Buzón colaborativo post-cuántico X-Wing listo para compartir.');
  }

  async function handleShareSelected(): Promise<void> {
    if (!selectedRecipe) return;
    const created = await backend.createDirectShareLink(selectedRecipe.doc);
    shareLinkUrl = created.share_url;
    notify('Enlace cifrado #key generado en cliente.');
  }

  async function handleCaptureOcrOrManual(rawText: string): Promise<void> {
    captureBusy = true;
    try {
      const created = await backend.captureFromOcrText(rawText);
      captureOpen = false;
      await refreshWorkspace();
      await selectRecipeItem(created);
      notify(`Receta «${created.doc.title}» estructurada localmente.`);
    } finally {
      captureBusy = false;
    }
  }

  async function handleUpdateBookSpec(
    patch: Partial<
      Pick<
        BookPreviewState,
        'title' | 'subtitle' | 'dedication' | 'binding_type' | 'template_style' | 'paper_ppi'
      >
    >,
  ): Promise<void> {
    bookPreview = await backend.previewBookStudio(
      {
        title: patch.title ?? bookPreview.title,
        subtitle: patch.subtitle ?? bookPreview.subtitle,
        dedication: patch.dedication ?? bookPreview.dedication,
        binding_type: patch.binding_type ?? bookPreview.binding_type,
        trim_size: bookPreview.trim_size,
        paper_ppi: patch.paper_ppi ?? bookPreview.paper_ppi,
        template_style: patch.template_style ?? bookPreview.template_style,
      },
      bookPreview.chapters,
    );
  }

  async function handleReorderChapters(chapters: BookChapterView[]): Promise<void> {
    bookPreview = await backend.previewBookStudio(
      {
        title: bookPreview.title,
        subtitle: bookPreview.subtitle,
        dedication: bookPreview.dedication,
        binding_type: bookPreview.binding_type,
        trim_size: bookPreview.trim_size,
        paper_ppi: bookPreview.paper_ppi,
        template_style: bookPreview.template_style,
      },
      chapters,
    );
  }

  async function handleQuotePrint(): Promise<void> {
    quotingPrint = true;
    try {
      printQuote = await backend.quotePrintOrder(
        bookPreview.estimated_pages,
        bookPreview.binding_type,
        1,
      );
    } finally {
      quotingPrint = false;
    }
  }

  async function handleExportJsonSnapshot(): Promise<void> {
    exportingBackup = true;
    try {
      const exported = await backend.exportEncryptedBackup();
      const bin = atob(exported.bytes_b64);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i += 1) {
        bytes[i] = bin.charCodeAt(i);
      }
      const blob = new Blob([bytes], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = exported.filename;
      a.click();
      URL.revokeObjectURL(url);
      notify(`Descargado ${exported.filename}`);
    } finally {
      exportingBackup = false;
    }
  }
</script>

{#if cookingModeActive && selectedRecipe}
  <ActiveCookingView
    recipe={selectedRecipe.doc}
    onSetWakeLock={(enabled) => backend.setCookingWakeLock(enabled)}
    onExit={() => {
      cookingModeActive = false;
    }}
  />
{:else}
  <div class="desktop-workspace">
    {#if toastMessage}
      <div class="toast-pill bento-card bento-mint" role="status" aria-live="polite">
        {toastMessage}
      </div>
    {/if}

    <!-- Conmutador compacto solo en pantallas móviles (< 960px) -->
    <nav class="mobile-column-tabs" aria-label="Secciones del área familiar">
      <button
        type="button"
        class="btn-pill {mobileSection === 'recipes' ? 'btn-primary-tangerine' : 'btn-neutral'}"
        onclick={() => {
          mobileSection = 'recipes';
        }}
      >
        Recetas ({recipes.length})
      </button>
      <button
        type="button"
        class="btn-pill {mobileSection === 'studio' ? 'btn-primary-tangerine' : 'btn-neutral'}"
        onclick={() => {
          mobileSection = 'studio';
        }}
      >
        Libro y Buzón
      </button>
      <button
        type="button"
        class="btn-pill {mobileSection === 'session' ? 'btn-primary-tangerine' : 'btn-neutral'}"
        onclick={() => {
          mobileSection = 'session';
        }}
      >
        Sesión PQC
      </button>
    </nav>

    <!-- COLUMNA 1: Barra lateral familiar y almacenamiento seguro -->
    <aside
      class="col-sidebar bento-card {mobileSection !== 'session' ? 'hide-on-mobile' : ''}"
      aria-label="Sesión familiar y almacenamiento local"
    >
      <div class="sidebar-brand">
        <span class="brand-dot" aria-hidden="true"></span>
        <div>
          <strong>cocinametu.es/app</strong>
          <span>Área Privada E2EE</span>
        </div>
      </div>

      <div class="session-status-box bento-mint">
        <span class="badge-pill badge-mint">
          {linkedInfo.channelId ? '● Canal QR Vinculado' : '● Modo Local Wasm'}
        </span>
        <p class="status-detail">
          {#if linkedInfo.channelId}
            Dispositivo: <strong>{linkedInfo.deviceLabel ?? linkedInfo.channelId}</strong> (seq #{linkedInfo.lastSeq})
          {:else}
            Ejecutando Rust + WebAssembly 100 % en tu navegador.
          {/if}
        </p>
        {#if linkedInfo.channelId}
          <button
            type="button"
            class="btn-pill btn-neutral full-width"
            onclick={() => void handleSyncPull()}
          >
            ↻ Sincronizar deltas E2EE
          </button>
        {/if}
      </div>

      <div class="sidebar-actions">
        <button
          type="button"
          class="btn-pill btn-primary-tangerine full-width"
          onclick={() => {
            captureMode = 'ocr';
            captureOpen = true;
          }}
        >
          + Capturar Nueva Receta
        </button>
        <button
          type="button"
          class="btn-pill btn-neutral full-width"
          onclick={onNavigateLanding}
        >
          ← Portada y QR `/`
        </button>
      </div>

      <fieldset class="storage-fieldset">
        <legend>Almacenamiento en este navegador</legend>
        <label class="radio-card">
          <input
            type="radio"
            name="web_persistence_mode"
            value="ephemeral_ram"
            checked={persistenceMode === 'ephemeral_ram'}
            onchange={() => void handlePersistenceChange('ephemeral_ram')}
          />
          <div>
            <strong>Sesión efímera en RAM</strong>
            <span>Destruye claves con `zeroize` al cerrar pestaña</span>
          </div>
        </label>

        <label class="radio-card">
          <input
            type="radio"
            name="web_persistence_mode"
            value="remember_encrypted"
            checked={persistenceMode === 'remember_encrypted'}
            onchange={() => void handlePersistenceChange('remember_encrypted')}
          />
          <div>
            <strong>Recordar en este equipo</strong>
            <span>Bóveda cifrada `XChaCha20-Poly1305` en OPFS/IndexedDB</span>
          </div>
        </label>
      </fieldset>

      <div class="logout-zone">
        <button
          type="button"
          class="btn-pill btn-wipe full-width"
          onclick={() => void handleLogoutAndWipe()}
        >
          ✕ Cerrar sesión y borrar datos locales
        </button>
      </div>
    </aside>

    <!-- COLUMNA 2: Panel Maestro-Detalle de Recetas -->
    <main
      class="col-master-detail {mobileSection !== 'recipes' ? 'hide-on-mobile' : ''}"
      id="workspace-recipes"
    >
      <section class="bento-card master-search-panel" aria-label="Buscador y catálogo familiar">
        <search>
          <NaturalSearchBar
            query={searchQuery}
            {detectedFilters}
            elapsedMs={searchElapsedMs}
            onSearchChange={(q) => void handleSearch(q)}
          />
        </search>

        <div class="recipe-strip" role="list">
          {#each visibleRecipes as item (item.doc.id)}
            <div
              role="listitem"
              class="strip-item {selectedRecipe?.doc.id === item.doc.id ? 'is-selected' : ''}"
            >
              <RecipeBentoCard
                {item}
                onOpen={(picked) => {
                  void selectRecipeItem(picked);
                }}
              />
            </div>
          {/each}
        </div>
      </section>

      {#if selectedRecipe}
        <section class="detail-container" aria-label="Detalle nutricional y pasos de la receta">
          {#if shareLinkUrl}
            <div class="bento-card bento-mint quick-open-share">
              <span>Enlace público `#key` listo:</span>
              <button
                type="button"
                class="btn-pill btn-neutral"
                onclick={() => {
                  if (shareLinkUrl) onOpenShareRoute(shareLinkUrl);
                }}
              >
                Probar visor público `/s/…#key` →
              </button>
            </div>
          {/if}

          <RecipeDetailView
            recipeItem={selectedRecipe}
            scaled={scaledRecipe}
            nutrition={nutritionView}
            selectedGoal={selectedVariantGoal}
            suggestions={variantSuggestions}
            {shareLinkUrl}
            onBack={() => {
              // En layout panorámico de 3 columnas mantenemos visible el maestro-detalle
            }}
            onServingsChange={(next) => {
              if (selectedRecipe) {
                void backend.scaleRecipe(selectedRecipe.doc, next).then((sc) => {
                  scaledRecipe = sc;
                });
              }
            }}
            onSelectVariantGoal={(goal) => {
              if (!selectedRecipe) return;
              selectedVariantGoal = goal;
              void backend.suggestVariants(selectedRecipe.doc, goal).then((list) => {
                variantSuggestions = list;
              });
            }}
            onSaveVariant={() => {
              if (!selectedRecipe || !selectedVariantGoal) return;
              void backend
                .saveVariantAsNewRecipe(
                  selectedRecipe.doc,
                  selectedVariantGoal,
                  variantSuggestions,
                )
                .then(async (created) => {
                  await refreshWorkspace();
                  await selectRecipeItem(created);
                  notify(`Variante «${created.doc.title}» guardada sin alterar la original.`);
                });
            }}
            onAttachPhoto={(dataUrl) => {
              if (!selectedRecipe) return;
              void backend.attachPhotoDataUrl(selectedRecipe.doc.id, dataUrl).then(async (upd) => {
                await refreshWorkspace();
                await selectRecipeItem(upd);
              });
            }}
            onShareRecipe={() => void handleShareSelected()}
            onStartCooking={() => {
              cookingModeActive = true;
            }}
          />
        </section>
      {/if}
    </main>

    <!-- COLUMNA 3: Estudio del Libro + Buzón Colaborativo Familiar -->
    <aside
      class="col-studio-mailbox {mobileSection !== 'studio' ? 'hide-on-mobile' : ''}"
      aria-label="Estudio del Libro y Buzón Familiar"
    >
      <section class="bento-card bento-berry mailbox-generator" aria-labelledby="ws-mailbox-title">
        <span class="badge-pill badge-berry">Buzón Colaborativo X-Wing</span>
        <h2 id="ws-mailbox-title">Recibir recetas de familiares</h2>
        <p class="small-copy">
          Genera un enlace `/m/box#pk_hash` para que tíos y abuelos aporten recetas cifradas desde su navegador.
        </p>

        <div class="mailbox-row">
          <label for="ws-box-id" class="visually-hidden">Identificador del buzón</label>
          <input
            id="ws-box-id"
            name="box_id"
            type="text"
            autocorrect="off"
            autocapitalize="none"
            spellcheck="false"
            bind:value={mailboxBoxName}
            class="box-input"
          />
          <button
            type="button"
            class="btn-pill btn-primary-tangerine"
            onclick={() => void handleCreateMailbox()}
          >
            Crear buzón
          </button>
        </div>

        {#if mailboxInviteUrl}
          <code class="invite-code">{mailboxInviteUrl}</code>
          <button
            type="button"
            class="btn-pill btn-neutral full-width"
            onclick={() => {
              if (mailboxInviteUrl) onOpenMailboxRoute(mailboxInviteUrl);
            }}
          >
            Abrir formulario público `/m/…#pk_hash` →
          </button>
        {/if}
      </section>

      <div class="studio-embed">
        <BookStudioView
          preview={bookPreview}
          quote={printQuote}
          {backupStatus}
          compilingPdf={false}
          {quotingPrint}
          {exportingBackup}
          onUpdateSpec={(patch) => void handleUpdateBookSpec(patch)}
          onReorderChapters={(chapters) => void handleReorderChapters(chapters)}
          onCompileAndDownloadPdfs={() => {
            notify(
              'Descarga la app de escritorio/móvil Tauri v2 para compilar interior.pdf y cover.pdf con Typst embebido.',
            );
          }}
          onRequestPrintQuote={() => void handleQuotePrint()}
          onExportBackup={() => void handleExportJsonSnapshot()}
          onOpenBackupTab={() => {
            mobileSection = 'session';
          }}
        />
      </div>
    </aside>
  </div>

  <CaptureRecipeDialog
    open={captureOpen}
    initialMode={captureMode}
    busy={captureBusy}
    onClose={() => {
      captureOpen = false;
    }}
    onSubmitOcrOrManual={(raw) => void handleCaptureOcrOrManual(raw)}
    onSubmitUrlOrHtml={(raw) => void handleCaptureOcrOrManual(raw)}
  />
{/if}

<style>
  .desktop-workspace {
    min-block-size: 100dvh;
    max-inline-size: 1680px;
    margin-inline: auto;
    padding: clamp(0.85rem, 1.8vw, 1.5rem);
    display: grid;
    grid-template-columns: 1fr;
    gap: 1.15rem;
    align-items: start;
  }

  @media (min-width: 960px) {
    .desktop-workspace {
      grid-template-columns: 268px minmax(0, 1fr);
    }

    .col-studio-mailbox {
      grid-column: 1 / -1;
    }

    .mobile-column-tabs {
      display: none !important;
    }

    .hide-on-mobile {
      display: flex !important;
    }
  }

  @media (min-width: 1280px) {
    .desktop-workspace {
      grid-template-columns: 264px minmax(0, 1.35fr) minmax(350px, 0.92fr);
    }

    .col-studio-mailbox {
      grid-column: auto;
    }
  }

  .mobile-column-tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  @media (max-width: 959px) {
    .hide-on-mobile {
      display: none !important;
    }
  }

  .toast-pill {
    position: fixed;
    inset-block-end: 1.25rem;
    inset-inline-end: 1.25rem;
    z-index: 40;
    padding: 0.75rem 1.1rem;
    font-weight: 600;
  }

  .col-sidebar {
    position: sticky;
    inset-block-start: 1rem;
    display: flex;
    flex-direction: column;
    gap: 1rem;
    padding: 1.2rem;
  }

  .sidebar-brand {
    display: flex;
    align-items: center;
    gap: 0.65rem;
  }

  .brand-dot {
    inline-size: 14px;
    block-size: 14px;
    border-radius: var(--radius-pill);
    background: var(--color-tangerine);
    box-shadow: 0 0 0 5px var(--color-tangerine-soft);
  }

  .sidebar-brand strong {
    display: block;
    font-family: var(--font-display);
    font-size: 1.08rem;
  }

  .sidebar-brand span {
    display: block;
    font-size: 0.76rem;
    color: var(--text-secondary);
  }

  .session-status-box {
    padding: 0.85rem;
    border-radius: var(--radius-md);
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
  }

  .status-detail {
    margin: 0;
    font-size: 0.8rem;
    color: var(--text-secondary);
  }

  .sidebar-actions {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .full-width {
    inline-size: 100%;
    justify-content: center;
  }

  .storage-fieldset {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 0.75rem;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 0.55rem;
  }

  .storage-fieldset legend {
    font-size: 0.78rem;
    font-weight: 700;
    padding-inline: 0.35rem;
    color: var(--text-secondary);
  }

  .radio-card {
    display: flex;
    align-items: flex-start;
    gap: 0.55rem;
    padding: 0.45rem;
    border-radius: var(--radius-sm);
    cursor: pointer;
    font-size: 0.8rem;
  }

  .radio-card input {
    margin-block-start: 0.2rem;
    accent-color: var(--color-tangerine);
  }

  .radio-card strong {
    display: block;
  }

  .radio-card span {
    display: block;
    font-size: 0.73rem;
    color: var(--text-secondary);
  }

  .logout-zone {
    border-block-start: 1px solid var(--border-subtle);
    padding-block-start: 0.8rem;
  }

  .btn-wipe {
    background: var(--color-berry-soft);
    color: #9F1239;
    border: 1px solid rgba(159, 18, 57, 0.22);
    font-weight: 700;
  }

  .col-master-detail,
  .col-studio-mailbox {
    display: flex;
    flex-direction: column;
    gap: 1.15rem;
    min-inline-size: 0;
  }

  .master-search-panel {
    display: flex;
    flex-direction: column;
    gap: 1rem;
    padding: 1.15rem;
  }

  .recipe-strip {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 0.85rem;
  }

  .strip-item.is-selected {
    border-radius: var(--radius-lg);
    outline: 2.5px solid var(--color-tangerine);
    outline-offset: 2px;
  }

  .detail-container {
    display: flex;
    flex-direction: column;
    gap: 0.85rem;
  }

  .quick-open-share {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.65rem;
    padding: 0.85rem 1.1rem;
  }

  .mailbox-generator {
    display: flex;
    flex-direction: column;
    gap: 0.65rem;
    padding: 1.25rem;
  }

  .mailbox-generator h2 {
    font-size: 1.2rem;
  }

  .small-copy {
    margin: 0;
    font-size: 0.85rem;
    color: var(--text-secondary);
  }

  .mailbox-row {
    display: flex;
    gap: 0.5rem;
  }

  .box-input {
    flex: 1;
    min-inline-size: 0;
    font: inherit;
    font-size: max(1rem, 1em);
    min-block-size: 44px;
    padding: 0.45rem 0.75rem;
    border-radius: var(--radius-pill);
    border: 1.5px solid var(--border-subtle);
    background: #FFFFFF;
  }

  .invite-code {
    font-size: 0.73rem;
    background: rgba(255, 255, 255, 0.78);
    padding: 0.45rem 0.65rem;
    border-radius: var(--radius-sm);
    word-break: break-all;
  }
</style>
