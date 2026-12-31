<script lang="ts">
  interface Props {
    open: boolean;
    initialMode: 'ocr' | 'url' | 'manual';
    busy: boolean;
    onClose: () => void;
    onSubmitOcrOrManual: (rawText: string) => void;
    onSubmitUrlOrHtml: (urlOrHtml: string) => void;
  }

  let {
    open,
    initialMode,
    busy,
    onClose,
    onSubmitOcrOrManual,
    onSubmitUrlOrHtml,
  }: Props = $props();

  let dialogEl: HTMLDialogElement | undefined = $state();
  let mode = $state<'ocr' | 'url' | 'manual'>('ocr');
  let ocrText = $state(
    'Bizcocho casero de yogur de la abuela (6 personas)\nTruco: No abrir el horno durante los primeros 25 minutos.\nIngredientes:\n- 3 huevos camperos\n- 125 g de yogur natural\n- 200 g de harina de trigo\n- 150 g de azúcar\n- 1 cucharada de aceite de oliva virgen extra\n- 16 g de levadura química\nPreparación:\n1. Batir los huevos con el yogur, el aceite y el azúcar durante 4 minutos.\n2. Incorporar la harina tamizada con la levadura.\n3. Hornear 35 minutos a 180 ºC hasta que salga limpio.',
  );
  let urlInput = $state('');
  let manualTitle = $state('');
  let manualTrick = $state('');
  let manualBody = $state('');
  let pressedOutside = false;

  $effect(() => {
    mode = initialMode;
  });

  $effect(() => {
    if (!dialogEl) return;
    if (open && !dialogEl.open) {
      dialogEl.showModal();
    } else if (!open && dialogEl.open) {
      dialogEl.close();
    }
  });

  function isOutsideRect(e: PointerEvent, el: HTMLDialogElement): boolean {
    const r = el.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  }

  function submitCurrent(event: SubmitEvent): void {
    event.preventDefault();
    if (mode === 'url') {
      if (urlInput.trim()) onSubmitUrlOrHtml(urlInput.trim());
      return;
    }
    if (mode === 'manual') {
      const assembled = [
        manualTitle.trim() || 'Receta familiar escrita a mano',
        manualTrick.trim() ? `Nota: ${manualTrick.trim()}` : '',
        manualBody.trim(),
      ]
        .filter(Boolean)
        .join('\n');
      if (assembled.trim()) onSubmitOcrOrManual(assembled);
      return;
    }
    if (ocrText.trim()) {
      onSubmitOcrOrManual(ocrText.trim());
    }
  }
</script>

<dialog
  bind:this={dialogEl}
  class="bento-dialog capture-dialog"
  aria-labelledby="capture-dialog-title"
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
  <div class="dialog-inner">
    <header class="dlg-head">
      <h1 id="capture-dialog-title">Capturar Receta en tu Dispositivo</h1>
      <button type="button" class="close-btn" aria-label="Cerrar captura" onclick={onClose}>
        ✕
      </button>
    </header>

    <div class="mode-tabs" role="group" aria-label="Método de captura">
      <button
        type="button"
        class="tab-pill"
        aria-pressed={mode === 'ocr'}
        onclick={() => {
          mode = 'ocr';
        }}
      >
        📷 Escáner OCR
      </button>
      <button
        type="button"
        class="tab-pill"
        aria-pressed={mode === 'url'}
        onclick={() => {
          mode = 'url';
        }}
      >
        🔗 URL / Web
      </button>
      <button
        type="button"
        class="tab-pill"
        aria-pressed={mode === 'manual'}
        onclick={() => {
          mode = 'manual';
        }}
      >
        ✍️ Escribir
      </button>
    </div>

    <form onsubmit={submitCurrent} class="capture-form">
      {#if mode === 'ocr'}
        <div class="field">
          <label for="ocr-manuscript-textarea">
            Texto extraído del manuscrito o foto (estructurado en local sin IA en la nube)
          </label>
          <textarea
            id="ocr-manuscript-textarea"
            rows="9"
            bind:value={ocrText}
            required
          ></textarea>
        </div>
      {:else if mode === 'url'}
        <div class="field">
          <label for="url-or-html-input">
            Enlace de receta o HTML con `schema.org/Recipe`
          </label>
          <textarea
            id="url-or-html-input"
            rows="5"
            bind:value={urlInput}
            placeholder="https://... o pega el código HTML de la receta"
            required
          ></textarea>
        </div>
      {:else}
        <div class="field">
          <label for="manual-title-input">Título del plato</label>
          <input
            id="manual-title-input"
            type="text"
            bind:value={manualTitle}
            placeholder="Ej. Lentejas estofadas de mamá"
            required
          />
        </div>
        <div class="field">
          <label for="manual-trick-input">El truco de casa (opcional)</label>
          <input
            id="manual-trick-input"
            type="text"
            bind:value={manualTrick}
            placeholder="Ej. Añadir una cucharadita de pimentón fuera del fuego"
          />
        </div>
        <div class="field">
          <label for="manual-body-textarea">Ingredientes y pasos</label>
          <textarea
            id="manual-body-textarea"
            rows="6"
            bind:value={manualBody}
            placeholder={"Ingredientes:\n- 300 g de lentejas\n- 2 zanahorias\nPreparación:\n1. Cocer 40 minutos a fuego suave."}
            required
          ></textarea>
        </div>
      {/if}

      <div class="dlg-actions">
        <button type="button" class="btn-pill btn-neutral" onclick={onClose}>
          Cancelar
        </button>
        <button type="submit" class="btn-pill btn-primary-tangerine" disabled={busy}>
          {busy ? 'Estructurando en Rust...' : 'Estructurar y Guardar'}
        </button>
      </div>
    </form>
  </div>
</dialog>

<style>
  dialog.capture-dialog[open] .dialog-inner {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  .dlg-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
  }

  .dlg-head h1 {
    font-size: 1.3rem;
  }

  .close-btn {
    border: 0;
    border-radius: var(--radius-pill);
    background: var(--bg-canvas);
    inline-size: 44px;
    block-size: 44px;
    cursor: pointer;
    font-weight: 800;
  }

  .mode-tabs {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 0.45rem;
  }

  .tab-pill {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--bg-card);
    font-weight: 700;
    font-size: 0.86rem;
    cursor: pointer;
    padding: 0.45rem 0.6rem;
  }

  .tab-pill[aria-pressed='true'] {
    background: var(--color-tangerine);
    border-color: var(--color-tangerine);
    color: var(--text-on-accent);
  }

  .capture-form {
    display: flex;
    flex-direction: column;
    gap: 0.85rem;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .field label {
    font-size: 0.82rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .field input,
  .field textarea {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
    padding: 0.65rem 0.85rem;
    color: var(--text-primary);
  }

  .dlg-actions {
    display: flex;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 0.65rem;
  }
</style>
