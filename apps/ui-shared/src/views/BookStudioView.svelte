<script lang="ts">
  import BackupStatusCard from '../components/BackupStatusCard.svelte';
  import type {
    BackupStatusView,
    BindingType,
    BookChapterView,
    BookPreviewState,
    BookTemplateStyle,
    PrintQuoteView,
  } from '../types.js';

  interface Props {
    preview: BookPreviewState;
    quote: PrintQuoteView | null;
    backupStatus: BackupStatusView | null;
    compilingPdf: boolean;
    quotingPrint: boolean;
    exportingBackup: boolean;
    onUpdateSpec: (
      patch: Partial<
        Pick<
          BookPreviewState,
          'title' | 'subtitle' | 'dedication' | 'binding_type' | 'template_style' | 'paper_ppi'
        >
      >,
    ) => void;
    onReorderChapters: (chapters: BookChapterView[]) => void;
    onCompileAndDownloadPdfs: () => void;
    onRequestPrintQuote: () => void;
    onExportBackup: (passphrase: string | null) => void;
    onOpenBackupTab: () => void;
  }

  let {
    preview,
    quote,
    backupStatus,
    compilingPdf,
    quotingPrint,
    exportingBackup,
    onUpdateSpec,
    onReorderChapters,
    onCompileAndDownloadPdfs,
    onRequestPrintQuote,
    onExportBackup,
    onOpenBackupTab,
  }: Props = $props();

  const bindings: Array<{ id: BindingType; label: string; hint: string }> = [
    { id: 'hardcover', label: 'Tapa Dura', hint: 'Cosido · Gutter 22 mm' },
    { id: 'paperback', label: 'Tapa Blanda', hint: 'Editorial · Gutter 18 mm' },
    { id: 'coil', label: 'Espiral de Cocina', hint: 'Abierto 360° · Gutter 28 mm' },
  ];

  function moveChapter(index: number, direction: -1 | 1): void {
    const target = index + direction;
    if (target < 0 || target >= preview.chapters.length) return;
    const copy = [...preview.chapters];
    const current = copy[index];
    const other = copy[target];
    if (!current || !other) return;
    copy[index] = other;
    copy[target] = current;
    onReorderChapters(copy);
  }

  let totalBookRecipes = $derived(
    preview.chapters.reduce((acc, ch) => acc + ch.recipe_ids.length, 0),
  );
</script>

<div class="studio-stack">
  <header class="studio-header">
    <div>
      <h1>Estudio Editorial del Libro Familiar</h1>
      <p class="sub">
        Maquetación de imprenta 100 % local con Typst: sangrado de 3 mm, lomo exacto e índice por ingrediente.
      </p>
    </div>
    <span class="badge-pill badge-berry">Typst Embebido Offline</span>
  </header>

  <section class="bento-card mockup-bento" aria-labelledby="book-mockup-title">
    <div class="mockup-grid">
      <div class="physical-book {preview.binding_type}" aria-hidden="true">
        {#if preview.binding_type === 'coil'}
          <div class="coil-rings">
            {#each [0, 1, 2, 3, 4, 5, 6] as r (r)}
              <span class="ring-loop"></span>
            {/each}
          </div>
        {:else}
          <div class="stitched-spine">
            <span>{preview.spine_width_mm.toFixed(1)} mm</span>
          </div>
        {/if}

        <div class="book-cover-face">
          <span class="cover-badge">
            {preview.binding_type === 'coil'
              ? 'ESPIRAL DE COCINA'
              : preview.binding_type === 'hardcover'
                ? 'TAPA DURA COSIDA'
                : 'EDICIÓN RÚSTICA'}
          </span>
          <strong>{preview.title}</strong>
          <span class="cover-sub">{preview.subtitle}</span>
          <span class="cover-metrics">
            {totalBookRecipes} recetas · ~{preview.estimated_pages} págs · lomo {preview.spine_width_mm.toFixed(2)} mm
          </span>
        </div>
      </div>

      <div class="spec-controls">
        <h2 id="book-mockup-title">Personaliza cubierta y encuadernación</h2>

        <div class="field-row">
          <label for="book-title-input">Título del libro</label>
          <input
            id="book-title-input"
            type="text"
            value={preview.title}
            oninput={(e) => onUpdateSpec({ title: (e.currentTarget as HTMLInputElement).value })}
          />
        </div>

        <div class="field-row">
          <label for="book-subtitle-input">Subtítulo</label>
          <input
            id="book-subtitle-input"
            type="text"
            value={preview.subtitle}
            oninput={(e) => onUpdateSpec({ subtitle: (e.currentTarget as HTMLInputElement).value })}
          />
        </div>

        <div class="field-row">
          <label for="book-dedication-input">Dedicatoria familiar</label>
          <textarea
            id="book-dedication-input"
            rows="2"
            value={preview.dedication}
            oninput={(e) =>
              onUpdateSpec({ dedication: (e.currentTarget as HTMLTextAreaElement).value })}
          ></textarea>
        </div>

        <div class="binding-selector" role="group" aria-label="Tipo de encuadernación">
          {#each bindings as b (b.id)}
            <button
              type="button"
              class="binding-btn"
              aria-pressed={preview.binding_type === b.id}
              onclick={() =>
                onUpdateSpec({
                  binding_type: b.id,
                  template_style:
                    b.id === 'coil' ? 'kitchen_coil' : preview.template_style,
                })}
            >
              <strong>{b.label}</strong>
              <span>{b.hint}</span>
            </button>
          {/each}
        </div>
      </div>
    </div>
  </section>

  <!-- Semáforo de Auditoría Fotográfica DPI en Rust -->
  {#if preview.all_photos_pass_dpi}
    <div class="bento-card bento-mint dpi-banner">
      <div>
        <strong>✓ Fotos auditadas en preimpresión: {preview.minimum_observed_dpi ? `${Math.round(preview.minimum_observed_dpi)} DPI` : '300 DPI listos'}</strong>
        <p class="small">Todas las imágenes superan el umbral mínimo de imprenta (220 DPI) sin riesgo de pixelado.</p>
      </div>
    </div>
  {:else}
    <div class="bento-card bento-saffron dpi-banner">
      <div>
        <strong>⚠ Aviso de resolución fotográfica (&lt; 220 DPI detectado)</strong>
        {#each preview.dpi_warnings as w (w.recipe_id)}
          <p class="small">{w.message_es}</p>
        {/each}
      </div>
      <button
        type="button"
        class="btn-pill btn-neutral"
        onclick={() =>
          onUpdateSpec({
            template_style:
              preview.template_style === 'modern_bento' ? 'classic_family' : 'modern_bento',
          })}
      >
        Adaptar plantilla segura en 1 toque
      </button>
    </div>
  {/if}

  <section class="bento-card chapters-bento" aria-labelledby="chapters-list-title">
    <div class="chapters-head">
      <h2 id="chapters-list-title">Capítulos Curados Localmente</h2>
      <span class="small">Reordena con un toque antes de generar los PDFs</span>
    </div>

    <ol class="chapters-list">
      {#each preview.chapters as ch, idx (ch.title)}
        <li class="chapter-row">
          <div class="ch-info">
            <strong>{idx + 1}. {ch.title}</strong>
            <span>{ch.recipe_ids.length} recetas · {ch.subtitle ?? 'Selección familiar'}</span>
          </div>
          <div class="ch-actions">
            <button
              type="button"
              class="reorder-btn"
              aria-label="Subir capítulo {ch.title}"
              disabled={idx === 0}
              onclick={() => moveChapter(idx, -1)}
            >
              ↑
            </button>
            <button
              type="button"
              class="reorder-btn"
              aria-label="Bajar capítulo {ch.title}"
              disabled={idx === preview.chapters.length - 1}
              onclick={() => moveChapter(idx, 1)}
            >
              ↓
            </button>
          </div>
        </li>
      {/each}
    </ol>

    <div class="editorial-dual-cta">
      <button
        type="button"
        class="btn-pill btn-soft-mint"
        disabled={compilingPdf}
        onclick={onCompileAndDownloadPdfs}
      >
        {compilingPdf
          ? 'Compilando Typst en local...'
          : '📄 Previsualizar / Descargar PDF de Imprenta (interior + cubierta)'}
      </button>

      <button
        type="button"
        class="btn-pill btn-primary-berry"
        disabled={quotingPrint}
        onclick={onRequestPrintQuote}
      >
        {quotingPrint ? 'Calculando tarifa...' : '📕 Enviar a Imprimir y Encuadernar'}
      </button>
    </div>

    {#if quote}
      <div class="bento-card bento-berry quote-box" aria-live="polite">
        <strong>Presupuesto Print-on-Demand ({quote.quote_id}):</strong>
        <span>
          Impresión: {(quote.printing_cents / 100).toFixed(2)} {quote.currency} · Envío: {(quote.shipping_cents / 100).toFixed(2)} {quote.currency} ·
          <strong>Total: {(quote.total_cents / 100).toFixed(2)} {quote.currency}</strong> (entrega estimada {quote.estimated_delivery_days} días)
        </span>
      </div>
    {/if}
  </section>

  <BackupStatusCard
    status={backupStatus}
    exporting={exportingBackup}
    onExportNow={onExportBackup}
    onOpenSettings={onOpenBackupTab}
  />
</div>

<style>
  .studio-stack {
    display: flex;
    flex-direction: column;
    gap: 1.15rem;
  }

  .studio-header {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: flex-start;
    gap: 0.75rem;
  }

  h1 {
    font-size: clamp(1.5rem, 2.8vw, 1.95rem);
  }

  h2 {
    font-size: 1.15rem;
  }

  .sub,
  .small {
    font-size: 0.88rem;
    color: var(--text-secondary);
  }

  .mockup-grid {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1.35rem;
    align-items: center;
  }

  @media (min-width: 820px) {
    .mockup-grid {
      grid-template-columns: 270px 1fr;
    }
  }

  .physical-book {
    display: flex;
    align-items: stretch;
    aspect-ratio: 170 / 220;
    max-inline-size: 260px;
    margin-inline: auto;
    inline-size: 100%;
    border-radius: 10px 22px 22px 10px;
    background: var(--bg-elevated);
    border: 2px solid var(--border-subtle);
    box-shadow: 0 14px 28px rgba(30, 25, 22, 0.12);
    overflow: hidden;
  }

  .stitched-spine {
    inline-size: 28px;
    background: var(--color-tangerine);
    color: #FFFFFF;
    display: flex;
    align-items: center;
    justify-content: center;
    writing-mode: vertical-rl;
    font-family: var(--font-mono);
    font-size: 0.72rem;
    font-weight: 700;
  }

  .coil-rings {
    inline-size: 26px;
    background: var(--color-saffron-soft);
    display: flex;
    flex-direction: column;
    justify-content: space-evenly;
    align-items: center;
    border-inline-end: 1px dashed var(--border-subtle);
  }

  .ring-loop {
    inline-size: 16px;
    block-size: 8px;
    border-radius: var(--radius-pill);
    border: 2.5px solid var(--text-primary);
  }

  .book-cover-face {
    flex: 1;
    padding: 1.2rem 1rem;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    background: linear-gradient(160deg, #FFFDF9 0%, #FFF2EB 100%);
  }

  .cover-badge {
    align-self: flex-start;
    font-size: 0.68rem;
    font-weight: 800;
    color: var(--color-berry-ink);
    background: var(--color-berry-soft);
    padding: 0.18rem 0.55rem;
    border-radius: var(--radius-pill);
  }

  .book-cover-face strong {
    font-family: var(--font-display);
    font-size: 1.2rem;
    line-height: 1.15;
  }

  .cover-sub {
    font-size: 0.8rem;
    color: var(--text-secondary);
  }

  .cover-metrics {
    font-family: var(--font-mono);
    font-size: 0.72rem;
    color: var(--text-secondary);
  }

  .spec-controls {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }

  .field-row {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }

  .field-row label {
    font-size: 0.8rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .field-row input,
  .field-row textarea {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-canvas);
    padding: 0.55rem 0.85rem;
    color: var(--text-primary);
  }

  .binding-selector {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 0.55rem;
  }

  @media (max-width: 560px) {
    .binding-selector {
      grid-template-columns: 1fr;
    }
  }

  .binding-btn {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.15rem;
    padding: 0.65rem 0.8rem;
    border-radius: var(--radius-md);
    border: 1.5px solid var(--border-subtle);
    background: var(--bg-canvas);
    text-align: left;
    cursor: pointer;
  }

  .binding-btn span {
    font-size: 0.75rem;
    color: var(--text-secondary);
  }

  .binding-btn[aria-pressed='true'] {
    border-color: var(--color-tangerine);
    background: var(--color-tangerine-soft);
  }

  .dpi-banner {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.8rem;
  }

  .chapters-bento {
    display: flex;
    flex-direction: column;
    gap: 0.9rem;
  }

  .chapters-head {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: baseline;
    gap: 0.5rem;
  }

  .chapters-list {
    list-style: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 0.55rem;
  }

  .chapter-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
    padding: 0.75rem 0.95rem;
    border-radius: var(--radius-md);
    background: var(--bg-canvas);
    border: 1px solid var(--border-subtle);
  }

  .ch-info {
    display: flex;
    flex-direction: column;
    gap: 0.15rem;
  }

  .ch-info span {
    font-size: 0.8rem;
    color: var(--text-secondary);
  }

  .ch-actions {
    display: flex;
    gap: 0.35rem;
  }

  .reorder-btn {
    inline-size: 44px;
    block-size: 44px;
    min-inline-size: 44px;
    min-block-size: 44px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-card);
    font-weight: 800;
    cursor: pointer;
  }

  .reorder-btn:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .editorial-dual-cta {
    display: grid;
    grid-template-columns: 1fr;
    gap: 0.75rem;
    margin-block-start: 0.35rem;
  }

  @media (min-width: 780px) {
    .editorial-dual-cta {
      grid-template-columns: 1.15fr 1fr;
    }
  }

  .quote-box {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    font-size: 0.9rem;
  }
</style>
