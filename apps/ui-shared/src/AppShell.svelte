<script lang="ts">
  import BottomNav from './components/BottomNav.svelte';
  import CaptureRecipeDialog from './components/CaptureRecipeDialog.svelte';
  import ActiveCookingView from './views/ActiveCookingView.svelte';
  import BackupPanel from './views/BackupPanel.svelte';
  import BookStudioView from './views/BookStudioView.svelte';
  import HomeBentoView from './views/HomeBentoView.svelte';
  import RecipeDetailView from './views/RecipeDetailView.svelte';
  import type {
    AppTab,
    BackupStatusView,
    BookChapterView,
    BookPreviewState,
    LinkedBrowserView,
    NutritionPerServingView,
    PrintQuoteView,
    RecetarioBackend,
    RecipeCardItem,
    ScaledRecipe,
    SearchDetectedFilters,
    SubstitutionGoal,
    VariantSuggestionItem,
  } from './types.js';

  interface Props {
    backend: RecetarioBackend;
    cookbookName?: string;
    initialShareBanner?: string | null;
  }

  let {
    backend,
    cookbookName = 'Recetario de Casa',
    initialShareBanner = null,
  }: Props = $props();

  let activeTab = $state<AppTab>('home');
  let recipes = $state<RecipeCardItem[]>([]);
  let visibleRecipes = $state<RecipeCardItem[]>([]);
  let searchQuery = $state('');
  let activeQuickChip = $state<string | null>(null);
  let detectedFilters = $state<SearchDetectedFilters | null>(null);
  let searchElapsedMs = $state<number | null>(null);

  let selectedRecipe = $state<RecipeCardItem | null>(null);
  let cookingModeActive = $state(false);
  let scaledRecipe = $state<ScaledRecipe | null>(null);
  let nutritionView = $state<NutritionPerServingView | null>(null);
  let selectedVariantGoal = $state<SubstitutionGoal | null>(null);
  let variantSuggestions = $state<VariantSuggestionItem[]>([]);
  let shareLinkUrl = $state<string | null>(null);

  let captureOpen = $state(false);
  let captureMode = $state<'ocr' | 'url' | 'manual'>('ocr');
  let captureBusy = $state(false);

  let bookPreview = $state<BookPreviewState>({
    title: 'Las Recetas de Nuestra Familia',
    subtitle: 'Edición impresa hecha en casa',
    dedication: 'Para que cada plato conserve la memoria de nuestra mesa.',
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
  let compilingPdf = $state(false);
  let quotingPrint = $state(false);

  let backupStatus = $state<BackupStatusView | null>(null);
  let linkedBrowsers = $state<LinkedBrowserView[]>([]);
  let exportingBackup = $state(false);
  let mailboxInviteLink = $state<string | null>(null);
  let toastMessage = $state<string | null>(null);

  $effect(() => {
    if (initialShareBanner) {
      toastMessage = initialShareBanner;
    }
  });

  function showToast(msg: string): void {
    toastMessage = msg;
    setTimeout(() => {
      if (toastMessage === msg) {
        toastMessage = null;
      }
    }, 4500);
  }

  function decodeBase64ToBytes(b64: string): Uint8Array {
    const normalized = b64.replace(/-/g, '+').replace(/_/g, '/');
    const padded = normalized + '='.repeat((4 - (normalized.length % 4)) % 4);
    const bin = atob(padded);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) {
      out[i] = bin.charCodeAt(i);
    }
    return out;
  }

  function triggerBrowserDownload(filename: string, bytes: Uint8Array, mimeType: string): void {
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    const blob = new Blob([copy.buffer], { type: mimeType });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 2000);
  }

  async function refreshAll(): Promise<void> {
    const list = await backend.listRecipes();
    recipes = list;
    visibleRecipes = list;
    backupStatus = await backend.getBackupStatus();
    if (backend.listLinkedBrowsers) {
      linkedBrowsers = await backend.listLinkedBrowsers();
    }
    if (list.length > 0) {
      bookPreview = await backend.previewBookStudio({
        title: bookPreview.title,
        subtitle: bookPreview.subtitle,
        dedication: bookPreview.dedication,
        binding_type: bookPreview.binding_type,
        trim_size: bookPreview.trim_size,
        paper_ppi: bookPreview.paper_ppi,
        template_style: bookPreview.template_style,
      });
    }
  }

  $effect(() => {
    void refreshAll();
  });

  async function runSearch(nextQuery: string, nextQuickChip: string | null): Promise<void> {
    searchQuery = nextQuery;
    activeQuickChip = nextQuickChip;
    const effective = [nextQuery.trim(), nextQuickChip ?? ''].filter(Boolean).join(' ').trim();
    if (!effective) {
      visibleRecipes = recipes;
      detectedFilters = null;
      searchElapsedMs = null;
      return;
    }
    const res = await backend.searchHybrid(effective, nextQuickChip);
    visibleRecipes = res.items;
    detectedFilters = res.detected_filters;
    searchElapsedMs = res.elapsed_ms;
  }

  async function openRecipeDetail(item: RecipeCardItem): Promise<void> {
    selectedRecipe = item;
    cookingModeActive = false;
    selectedVariantGoal = null;
    variantSuggestions = [];
    shareLinkUrl = null;
    const [scaled, nutri] = await Promise.all([
      backend.scaleRecipe(item.doc, item.doc.servings_base),
      backend.analyzeNutrition(item.doc),
    ]);
    scaledRecipe = scaled;
    nutritionView = nutri;
  }

  async function handleServingsChange(nextServings: number): Promise<void> {
    if (!selectedRecipe) return;
    scaledRecipe = await backend.scaleRecipe(selectedRecipe.doc, nextServings);
  }

  async function handleSelectVariantGoal(goal: SubstitutionGoal): Promise<void> {
    if (!selectedRecipe) return;
    selectedVariantGoal = goal;
    variantSuggestions = await backend.suggestVariants(selectedRecipe.doc, goal);
  }

  async function handleSaveVariant(): Promise<void> {
    if (!selectedRecipe || !selectedVariantGoal) return;
    const created = await backend.saveVariantAsNewRecipe(
      selectedRecipe.doc,
      selectedVariantGoal,
      variantSuggestions,
    );
    await refreshAll();
    await openRecipeDetail(created);
    showToast(`Variante guardada: «${created.doc.title}»`);
  }

  async function handleAttachPhoto(dataUrl: string): Promise<void> {
    if (!selectedRecipe) return;
    const updated = await backend.attachPhotoDataUrl(selectedRecipe.doc.id, dataUrl);
    await refreshAll();
    selectedRecipe = updated;
    showToast('Fotografía familiar añadida en local');
  }

  async function handleShareRecipe(): Promise<void> {
    if (!selectedRecipe) return;
    const shared = await backend.createDirectShareLink(selectedRecipe.doc);
    shareLinkUrl = shared.share_url;
    showToast(`Enlace cifrado #key listo (${shared.byte_length} bytes opacos)`);
  }

  async function handleCaptureOcrOrManual(rawText: string): Promise<void> {
    captureBusy = true;
    try {
      const created = await backend.captureFromOcrText(rawText);
      captureOpen = false;
      await refreshAll();
      await openRecipeDetail(created);
      showToast(`Receta estructurada en local: «${created.doc.title}»`);
    } catch (err) {
      showToast(`No se pudo estructurar la receta: ${String(err)}`);
    } finally {
      captureBusy = false;
    }
  }

  async function handleCaptureUrl(urlOrHtml: string): Promise<void> {
    captureBusy = true;
    try {
      const created = await backend.importFromHtmlOrUrl(urlOrHtml);
      captureOpen = false;
      await refreshAll();
      await openRecipeDetail(created);
      showToast(`Receta importada: «${created.doc.title}»`);
    } catch (err) {
      showToast(`No se pudo importar desde la URL/HTML: ${String(err)}`);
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
    const merged = {
      title: patch.title ?? bookPreview.title,
      subtitle: patch.subtitle ?? bookPreview.subtitle,
      dedication: patch.dedication ?? bookPreview.dedication,
      binding_type: patch.binding_type ?? bookPreview.binding_type,
      trim_size: bookPreview.trim_size,
      paper_ppi: patch.paper_ppi ?? bookPreview.paper_ppi,
      template_style: patch.template_style ?? bookPreview.template_style,
    };
    bookPreview = await backend.previewBookStudio(merged, bookPreview.chapters);
  }

  async function handleReorderChapters(nextChapters: BookChapterView[]): Promise<void> {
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
      nextChapters,
    );
  }

  async function handleCompileAndDownloadPdfs(): Promise<void> {
    compilingPdf = true;
    try {
      const compiled = await backend.compileBookPdfs(
        {
          title: bookPreview.title,
          subtitle: bookPreview.subtitle,
          dedication: bookPreview.dedication,
          binding_type: bookPreview.binding_type,
          trim_size: bookPreview.trim_size,
          paper_ppi: bookPreview.paper_ppi,
          template_style: bookPreview.template_style,
        },
        bookPreview.chapters,
      );
      triggerBrowserDownload(
        'interior.pdf',
        decodeBase64ToBytes(compiled.interior_pdf_b64),
        'application/pdf',
      );
      triggerBrowserDownload(
        'cover.pdf',
        decodeBase64ToBytes(compiled.cover_pdf_b64),
        'application/pdf',
      );
      showToast(
        `PDFs listos: interior (${compiled.interior_page_count} págs) + cubierta (lomo ${compiled.spine_width_mm.toFixed(2)} mm)`,
      );
    } catch (err) {
      showToast(`Aviso al generar PDFs: ${String(err)}`);
    } finally {
      compilingPdf = false;
    }
  }

  async function handleRequestPrintQuote(): Promise<void> {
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

  async function handleExportBackup(passphrase: string | null): Promise<void> {
    exportingBackup = true;
    try {
      const snap = await backend.exportEncryptedBackup(passphrase);
      triggerBrowserDownload(
        snap.filename,
        decodeBase64ToBytes(snap.bytes_b64),
        'application/octet-stream',
      );
      backupStatus = await backend.getBackupStatus();
      showToast(`Copia exportada: ${snap.filename} (${snap.unique_blobs} archivos multimedia únicos)`);
    } catch (err) {
      showToast(`No se pudo exportar la copia: ${String(err)}`);
    } finally {
      exportingBackup = false;
    }
  }

  async function handleCreateMailbox(boxId: string): Promise<void> {
    const link = await backend.createCollaborativeMailbox(boxId);
    mailboxInviteLink = link;
    showToast('Buzón post-cuántico X-Wing listo para compartir');
  }

  async function handleSubmitToMailbox(inviteUrl: string, recipeId: string): Promise<void> {
    const found = recipes.find((r) => r.doc.id === recipeId);
    if (!found) return;
    try {
      const res = await backend.submitToCollaborativeMailbox(inviteUrl, found.doc);
      showToast(
        `Receta sellada con X-Wing (${res.sealed_bytes} B) para buzón «${res.box_id}»`,
      );
    } catch (err) {
      showToast(`Verificación anti-MITM / buzón rechazó el envío: ${String(err)}`);
    }
  }

  async function handleImportShareFragment(blobB64: string, fragmentKey: string): Promise<void> {
    try {
      const bytes = decodeBase64ToBytes(blobB64);
      const imported = await backend.importDirectSharePayload(bytes, fragmentKey);
      await refreshAll();
      await openRecipeDetail(imported);
      showToast(`Receta familiar descifrada: «${imported.doc.title}»`);
    } catch (err) {
      showToast(`Clave #key inválida o paquete corrupto: ${String(err)}`);
    }
  }

  async function handlePairWebQr(
    relayUrl: string,
    qrUri: string,
    deviceLabel: string,
  ): Promise<void> {
    if (!backend.pairWebQrSession) return;
    try {
      const linked = await backend.pairWebQrSession(relayUrl, qrUri, deviceLabel);
      if (backend.listLinkedBrowsers) {
        linkedBrowsers = await backend.listLinkedBrowsers();
      }
      showToast(`Navegador vinculado con X-Wing + ML-DSA-65: «${linked.device_label}»`);
    } catch (err) {
      showToast(`Error vinculando QR Web: ${String(err)}`);
    }
  }

  async function handleRevokeLinkedBrowser(channelId: string): Promise<void> {
    if (!backend.revokeLinkedBrowser) return;
    try {
      await backend.revokeLinkedBrowser(channelId);
      if (backend.listLinkedBrowsers) {
        linkedBrowsers = await backend.listLinkedBrowsers();
      }
      showToast(`Acceso web revocado inmediatamente (${channelId})`);
    } catch (err) {
      showToast(`No se pudo revocar el navegador: ${String(err)}`);
    }
  }
</script>

{#if cookingModeActive && selectedRecipe}
  <div class="cooking-fullscreen">
    <main class="app-main">
      <ActiveCookingView
        recipe={selectedRecipe.doc}
        onSetWakeLock={(enabled) => backend.setCookingWakeLock(enabled)}
        onExit={() => {
          cookingModeActive = false;
        }}
      />
    </main>
  </div>
{:else}
  <div class="app-shell">
    <BottomNav
      {activeTab}
      {cookbookName}
      onSelectTab={(tab) => {
        activeTab = tab;
        selectedRecipe = null;
      }}
      onOpenCapture={() => {
        captureMode = 'ocr';
        captureOpen = true;
      }}
    />

    <main class="app-main" id="main-content">
      {#if toastMessage}
        <div class="toast-banner bento-mint" role="status" aria-live="polite">
          <span>{toastMessage}</span>
        </div>
      {/if}

      {#if selectedRecipe}
        <RecipeDetailView
          recipeItem={selectedRecipe}
          scaled={scaledRecipe}
          nutrition={nutritionView}
          selectedGoal={selectedVariantGoal}
          suggestions={variantSuggestions}
          {shareLinkUrl}
          onBack={() => {
            selectedRecipe = null;
          }}
          onServingsChange={handleServingsChange}
          onSelectVariantGoal={handleSelectVariantGoal}
          onSaveVariant={handleSaveVariant}
          onAttachPhoto={handleAttachPhoto}
          onShareRecipe={handleShareRecipe}
          onStartCooking={() => {
            cookingModeActive = true;
          }}
        />
      {:else if activeTab === 'home'}
        <HomeBentoView
          {cookbookName}
          recipes={visibleRecipes}
          {searchQuery}
          {activeQuickChip}
          {detectedFilters}
          {searchElapsedMs}
          showHero={true}
          onSearchChange={(q) => void runSearch(q, activeQuickChip)}
          onSelectQuickChip={(chip) => void runSearch(searchQuery, chip)}
          onOpenRecipe={(item) => void openRecipeDetail(item)}
          onCaptureMode={(m) => {
            captureMode = m;
            captureOpen = true;
          }}
        />
      {:else if activeTab === 'recipes'}
        <HomeBentoView
          {cookbookName}
          recipes={visibleRecipes}
          {searchQuery}
          {activeQuickChip}
          {detectedFilters}
          {searchElapsedMs}
          showHero={false}
          onSearchChange={(q) => void runSearch(q, activeQuickChip)}
          onSelectQuickChip={(chip) => void runSearch(searchQuery, chip)}
          onOpenRecipe={(item) => void openRecipeDetail(item)}
          onCaptureMode={(m) => {
            captureMode = m;
            captureOpen = true;
          }}
        />
      {:else if activeTab === 'books'}
        <BookStudioView
          preview={bookPreview}
          quote={printQuote}
          {backupStatus}
          {compilingPdf}
          {quotingPrint}
          {exportingBackup}
          onUpdateSpec={(patch) => void handleUpdateBookSpec(patch)}
          onReorderChapters={(chs) => void handleReorderChapters(chs)}
          onCompileAndDownloadPdfs={() => void handleCompileAndDownloadPdfs()}
          onRequestPrintQuote={() => void handleRequestPrintQuote()}
          onExportBackup={(pw) => void handleExportBackup(pw)}
          onOpenBackupTab={() => {
            activeTab = 'settings';
          }}
        />
      {:else}
        <BackupPanel
          status={backupStatus}
          {recipes}
          {linkedBrowsers}
          {exportingBackup}
          {mailboxInviteLink}
          onExportBackup={(pw) => void handleExportBackup(pw)}
          onCreateMailbox={(boxId) => void handleCreateMailbox(boxId)}
          onSubmitToMailbox={(inv, recId) => void handleSubmitToMailbox(inv, recId)}
          onImportShareFragment={(blob, key) => void handleImportShareFragment(blob, key)}
          onPairWebQr={backend.pairWebQrSession
            ? (relay, qr, label) => void handlePairWebQr(relay, qr, label)
            : undefined}
          onRevokeLinkedBrowser={backend.revokeLinkedBrowser
            ? (chId) => void handleRevokeLinkedBrowser(chId)
            : undefined}
        />
      {/if}
    </main>

    <CaptureRecipeDialog
      open={captureOpen}
      initialMode={captureMode}
      busy={captureBusy}
      onClose={() => {
        captureOpen = false;
      }}
      onSubmitOcrOrManual={(raw) => void handleCaptureOcrOrManual(raw)}
      onSubmitUrlOrHtml={(url) => void handleCaptureUrl(url)}
    />
  </div>
{/if}

<style>
  .toast-banner {
    border-radius: var(--radius-pill);
    padding: 0.65rem 1.15rem;
    font-size: 0.88rem;
    font-weight: 700;
    color: var(--color-mint-ink);
    margin-block-end: 1rem;
    box-shadow: var(--shadow-bento);
  }

  .cooking-fullscreen {
    min-block-size: 100dvh;
    background: var(--bg-canvas);
  }
</style>
