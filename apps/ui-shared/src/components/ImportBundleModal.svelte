<script lang="ts">
  import { onDestroy, tick } from 'svelte';
  import { readFileAsBase64 } from '../browserFiles.js';
  import { photoToLuma } from '../photo.js';
  import { userMessage } from '../userMessage.js';
  import CategoryIllustration from './CategoryIllustration.svelte';
  import type {
    ImportChoice,
    ImportPreview,
    ImportPreviewRecipe,
    ImportResult,
    ImportSource,
    RecetarioBackend,
  } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    open: boolean;
    /** La aplicación está cerrada: la cámara no puede seguir encendida debajo. */
    locked?: boolean;
    /** Enlace ya conocido (por ejemplo, el de la página abierta): se abre directamente. */
    initialText?: string | null;
    /** Vista previa ya abierta (por ejemplo, cambios en conflicto llegados desde otro dispositivo). */
    initialPreview?: ImportPreview | null;
    /** Avisos que esperan detrás de `initialPreview`. */
    pendingAfter?: number;
    onClose: () => void;
    onImported: (result: ImportResult) => void;
  }

  let { backend, open, locked = false, initialText = null, initialPreview = null, pendingAfter = 0, onClose, onImported }: Props = $props();

  type Step = 'source' | 'passphrase' | 'review' | 'done';

  // `BarcodeDetector` (lectura de códigos por el sistema) no está en los tipos DOM de TypeScript.
  interface DetectedCode {
    rawValue: string;
  }
  interface QrDetector {
    detect(source: HTMLVideoElement): Promise<DetectedCode[]>;
  }
  type QrDetectorConstructor = new (options: { formats: string[] }) => QrDetector;

  function qrDetectorConstructor(): QrDetectorConstructor | null {
    return (globalThis as { BarcodeDetector?: QrDetectorConstructor }).BarcodeDetector ?? null;
  }

  const canScanCodes =
    qrDetectorConstructor() !== null &&
    typeof navigator !== 'undefined' &&
    typeof navigator.mediaDevices?.getUserMedia === 'function';

  let dialogEl: HTMLDialogElement | undefined = $state();
  let titleEl: HTMLHeadingElement | undefined = $state();
  let fileInputEl: HTMLInputElement | undefined = $state();
  let codePhotoEl: HTMLInputElement | undefined = $state();
  let videoEl: HTMLVideoElement | undefined = $state();
  let pressedOutside = false;
  let wasOpen = false;
  let shownPreview: ImportPreview | null = null;
  /** Cambia al reiniciar la ventana: las respuestas de antes ya no se pintan. */
  let session = 0;
  let mounted = true;
  let cameraStream: MediaStream | null = null;
  let scanTimer: ReturnType<typeof setTimeout> | null = null;

  onDestroy(() => {
    mounted = false;
    stopScanning();
  });

  let step = $state<Step>('source');
  let busy = $state(false);
  let errorText = $state<string | null>(null);
  let pastedText = $state('');
  let pendingFileB64 = $state<string | null>(null);
  let passphrase = $state('');
  let scanning = $state(false);
  let preview = $state<ImportPreview | null>(null);
  let choices = $state<Record<number, ImportChoice>>({});
  let kcalByIndex = $state<Record<number, number>>({});
  let result = $state<ImportResult | null>(null);

  let recipesToWrite = $derived(
    preview
      ? preview.recipes.filter((entry) => {
          const choice = choices[entry.index];
          return choice !== undefined && choice !== 'skip' && entry.conflict.kind !== 'identical';
        }).length
      : 0,
  );

  /**
   * En los cambios de un ordenador, no guardar nada también hay que poder confirmarlo: es lo que
   * hace que no se vuelvan a enseñar.
   */
  let fromComputer = $derived(preview?.recipes.some((entry) => entry.sync_id) ?? false);
  let keepLabel = $derived.by(() => {
    const entries = preview?.recipes ?? [];
    if (entries.some((entry) => entry.conflict.kind !== 'changed')) return 'No guardar';
    return entries.length === 1 ? 'Dejar la mía' : 'Dejar las mías';
  });

  let statusText = $derived.by(() => {
    if (busy) return step === 'review' ? 'Guardando…' : 'Abriendo…';
    return step === 'done' && result ? resultLines(result).join(' ') : '';
  });
  let announced = $state('');

  // El texto se escribe un momento después, cuando la región ya está en la ventana abierta: si
  // llega a la vez que la ventana, los lectores de pantalla no lo leen.
  $effect(() => {
    const text = statusText;
    const timer = setTimeout(() => (announced = text), 100);
    return () => clearTimeout(timer);
  });

  function loadReadyPreview(nextPreview: ImportPreview): void {
    preview = nextPreview;
    const initial: Record<number, ImportChoice> = {};
    for (const entry of nextPreview.recipes) {
      initial[entry.index] = defaultChoice(entry);
    }
    choices = initial;
    step = 'review';
    void loadCalories(nextPreview);
  }

  $effect(() => {
    // Con la ventana ya abierta puede llegar el aviso siguiente de la cola.
    if (open && (!wasOpen || initialPreview !== shownPreview)) {
      resetModal();
      if (initialPreview) {
        loadReadyPreview(initialPreview);
      } else {
        const known = initialText?.trim();
        if (known) {
          pastedText = known;
          void analyse({ kind: 'text', text: known });
        }
      }
    }
    if (!open && wasOpen) {
      stopScanning();
    }
    wasOpen = open;
    shownPreview = initialPreview;
  });

  $effect(() => {
    // Tras Escape, `open` sigue en `true`: el aviso siguiente es lo que obliga a abrir de nuevo.
    void initialPreview;
    if (!dialogEl) return;
    if (open && !dialogEl.open) {
      dialogEl.showModal();
      // El foco inicial va al título: así se anuncia la ventana y no queda marcado «Cerrar».
      titleEl?.focus();
    } else if (!open && dialogEl.open) {
      dialogEl.close();
    }
  });

  let focusedView = '';
  let focusedError: string | null = null;

  // Al cambiar de paso desaparece el control que tenía el foco.
  $effect(() => {
    const view = `${step}|${preview?.import_token}|${scanning}|${busy && step === 'source'}`;
    const error = step === 'source' || step === 'passphrase' ? errorText : null;
    if (!open) {
      focusedView = '';
      focusedError = null;
      return;
    }
    const newError = error !== null && error !== focusedError;
    const changed = view !== focusedView || newError;
    focusedView = view;
    focusedError = error;
    if (changed) void tick().then(() => placeFocus(newError));
  });

  /** Tras un error se vuelve a la casilla que hay que corregir; si no, al título del paso. */
  function placeFocus(afterError: boolean): void {
    if (!open || !dialogEl?.open) return;
    const field = afterError
      ? dialogEl.querySelector<HTMLInputElement>('input[type="text"], input[type="password"]')
      : null;
    (field ?? titleEl)?.focus();
  }

  $effect(() => {
    // La ventana sigue abierta; al identificarse se puede volver a pulsar «Leer un código».
    if (locked) stopScanning();
  });

  function resetModal(): void {
    session += 1;
    stopScanning();
    step = 'source';
    busy = false;
    errorText = null;
    pastedText = '';
    pendingFileB64 = null;
    passphrase = '';
    preview = null;
    choices = {};
    kcalByIndex = {};
    result = null;
  }

  function isOutsideRect(e: PointerEvent, el: HTMLDialogElement): boolean {
    const r = el.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  }

  function defaultChoice(entry: ImportPreviewRecipe): ImportChoice {
    if (entry.conflict.kind === 'new') return 'save';
    if (entry.conflict.kind === 'changed') return 'save_as_family_variant';
    return 'skip';
  }

  async function analyse(source: ImportSource): Promise<void> {
    const current = session;
    busy = true;
    errorText = null;
    try {
      const outcome = await backend.previewImport(source);
      if (current !== session) return;
      if (outcome.status === 'passphrase_required') {
        step = 'passphrase';
        return;
      }
      if (outcome.status === 'wrong_passphrase') {
        step = 'passphrase';
        passphrase = '';
        errorText = 'La contraseña no es correcta. Inténtalo de nuevo.';
        return;
      }
      loadReadyPreview(outcome.preview);
    } catch (err) {
      if (current !== session) return;
      step = pendingFileB64 && step === 'passphrase' ? 'passphrase' : 'source';
      errorText = userMessage(
        err,
        'No se pudo abrir. Comprueba que el enlace o el archivo estén completos e inténtalo de nuevo.',
      );
    } finally {
      if (current === session) busy = false;
    }
  }

  /** Calorías por persona de cada receta recibida, para la vista previa. Si falla, no se muestran. */
  async function loadCalories(current: ImportPreview): Promise<void> {
    for (const entry of current.recipes) {
      try {
        const nutrition = await backend.analyzeNutrition(entry.card.doc);
        // `preview` es un proxy de estado: se compara por identificador, no por referencia.
        if (preview?.import_token !== current.import_token) return;
        kcalByIndex = { ...kcalByIndex, [entry.index]: Math.round(nutrition.kcal) };
      } catch {
        // La receta se muestra sin el dato de calorías.
      }
    }
  }

  function submitPastedText(event: SubmitEvent): void {
    event.preventDefault();
    const text = pastedText.trim();
    if (text.length === 0) return;
    pendingFileB64 = null;
    void analyse({ kind: 'text', text });
  }

  async function handleFilePick(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    const current = session;
    try {
      pendingFileB64 = await readFileAsBase64(file);
    } catch {
      errorText = 'No se pudo leer el archivo.';
      return;
    }
    if (current !== session) return;
    passphrase = '';
    await analyse({ kind: 'cocina_file', bytes_b64: pendingFileB64, passphrase: null });
  }

  function submitPassphrase(event: SubmitEvent): void {
    event.preventDefault();
    if (busy || !pendingFileB64 || passphrase.length === 0) return;
    void analyse({ kind: 'cocina_file', bytes_b64: pendingFileB64, passphrase });
  }

  /** Donde no se puede leer con la cámara en directo (iPhone), el código se lee de una foto. */
  async function handleCodePhoto(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file || !backend.readQrPhoto) return;
    const current = session;
    busy = true;
    errorText = null;
    let text: string;
    try {
      const { width, height, lumaB64 } = await photoToLuma(file);
      text = await backend.readQrPhoto(width, height, lumaB64);
    } catch (err) {
      if (current !== session) return;
      busy = false;
      errorText = userMessage(err, 'No vemos el código en la foto. Prueba otra vez.');
      return;
    }
    if (current !== session) return;
    pendingFileB64 = null;
    await analyse({ kind: 'text', text });
  }

  async function startScanning(): Promise<void> {
    const Detector = qrDetectorConstructor();
    if (!Detector || !open || !mounted || locked) return;
    errorText = null;
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: 'environment' },
      });
    } catch {
      if (mounted && open) {
        errorText = 'No se pudo usar la cámara. Revisa que CocinameTu tenga permiso para usarla.';
      }
      return;
    }
    if (!mounted || !open || locked) {
      for (const track of stream.getTracks()) {
        track.stop();
      }
      return;
    }
    stopScanning();
    cameraStream = stream;
    scanning = true;
    await tick();
    if (!mounted || !open || locked || !videoEl) {
      stopScanning();
      return;
    }
    videoEl.srcObject = cameraStream;
    try {
      await videoEl.play();
    } catch {
      stopScanning();
      if (mounted && open) {
        errorText = 'No se pudo mostrar la imagen de la cámara.';
      }
      return;
    }
    if (!mounted || !open || !scanning || !videoEl) {
      stopScanning();
      return;
    }
    const detector = new Detector({ formats: ['qr_code'] });
    const readFrame = async (): Promise<void> => {
      if (!scanning || !videoEl || !mounted || !open) return;
      try {
        const codes = await detector.detect(videoEl);
        if (!scanning || !mounted || !open) return;
        const text = codes[0]?.rawValue;
        if (text) {
          stopScanning();
          pendingFileB64 = null;
          await analyse({ kind: 'text', text });
          return;
        }
      } catch {
        // Fotograma sin código legible: se prueba con el siguiente.
      }
      if (!scanning || !mounted || !open) return;
      scanTimer = setTimeout(() => void readFrame(), 250);
    };
    void readFrame();
  }

  function stopScanning(): void {
    scanning = false;
    if (scanTimer !== null) {
      clearTimeout(scanTimer);
      scanTimer = null;
    }
    if (videoEl) {
      videoEl.srcObject = null;
    }
    if (cameraStream) {
      for (const track of cameraStream.getTracks()) {
        track.stop();
      }
      cameraStream = null;
    }
  }

  function setChoice(index: number, choice: ImportChoice): void {
    choices = { ...choices, [index]: choice };
  }

  async function applyChoices(): Promise<void> {
    if (busy || !preview) return;
    const current = session;
    busy = true;
    errorText = null;
    try {
      const decisions = preview.recipes.map((entry) => ({
        index: entry.index,
        choice: choices[entry.index] ?? 'skip',
      }));
      const done = await backend.applyImport(preview.import_token, decisions);
      // Las recetas ya están guardadas aunque mientras tanto se haya pasado a otro aviso.
      onImported(done);
      if (current !== session) return;
      // Al dejar las cosas como estaban no hay «recetas guardadas» que anunciar.
      if (fromComputer && decisions.every((decision) => decision.choice === 'skip')) {
        onClose();
        return;
      }
      result = done;
      step = 'done';
    } catch (err) {
      if (current !== session) return;
      errorText = userMessage(err, 'No se pudieron guardar las recetas. Inténtalo de nuevo.');
    } finally {
      if (current === session) busy = false;
    }
  }

  function welcomeTitle(current: ImportPreview): string {
    const count = current.recipes.length;
    const what = count === 1 ? 'una receta' : `${count} recetas`;
    return current.shared_by
      ? `¡Te han pasado ${what} de ${current.shared_by}!`
      : `¡Te han pasado ${what}!`;
  }

  function resultLines(done: ImportResult): string[] {
    const lines: string[] = [];
    if (done.saved_new > 0) {
      lines.push(done.saved_new === 1 ? '1 receta nueva guardada.' : `${done.saved_new} recetas nuevas guardadas.`);
    }
    if (done.saved_as_variant > 0) {
      lines.push(
        done.saved_as_variant === 1
          ? '1 guardada al lado de la tuya.'
          : `${done.saved_as_variant} guardadas al lado de las tuyas.`,
      );
    }
    if (done.updated > 0) {
      lines.push(done.updated === 1 ? '1 receta tuya actualizada.' : `${done.updated} recetas tuyas actualizadas.`);
    }
    if (done.already_present > 0) {
      lines.push(
        done.already_present === 1 ? '1 ya la tenías igual.' : `${done.already_present} ya las tenías iguales.`,
      );
    }
    if (done.skipped > 0) {
      lines.push(done.skipped === 1 ? '1 no se ha guardado.' : `${done.skipped} no se han guardado.`);
    }
    return lines;
  }
</script>

<dialog
  bind:this={dialogEl}
  class="bento-dialog import-modal"
  aria-labelledby="import-modal-title"
  onclose={() => {
    if (dialogEl) dialogEl.returnValue = '';
    stopScanning();
    // Si la ha cerrado la propia aplicación (`open` ya es `false`), no hay nada más que avisar.
    if (open) onClose();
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
  <div class="modal-inner">
    <header class="modal-head">
      <h1 id="import-modal-title" tabindex="-1" bind:this={titleEl}>
        {#if step === 'review' && preview}
          {welcomeTitle(preview)}
        {:else if step === 'done'}
          Recetas guardadas
        {:else if step === 'passphrase'}
          Este archivo tiene contraseña
        {:else}
          Una receta que te han enviado
        {/if}
      </h1>
      <button type="button" class="close-btn" aria-label="Cerrar" onclick={onClose}>✕</button>
    </header>

    {#if step === 'source'}
      {#if scanning}
        <p class="lead">Apunta con la cámara al código de la otra pantalla.</p>
        <!-- svelte-ignore a11y_media_has_caption -->
        <video bind:this={videoEl} class="camera-view" playsinline muted></video>
        <button type="button" class="btn-pill btn-neutral" onclick={stopScanning}>
          Apagar la cámara
        </button>
      {:else if busy}
        <p class="lead">Abriendo…</p>
      {:else}
        <p class="lead">
          Copia el enlace del mensaje y pégalo aquí. En el móvil, mantén el dedo sobre el enlace; en
          el ordenador, pulsa sobre él con el botón derecho. Después elige «Copiar».
        </p>

        <form class="paste-form" onsubmit={submitPastedText}>
          <div class="field">
            <label for="import-pasted-link">Pega aquí el enlace que te han enviado</label>
            <input
              id="import-pasted-link"
              type="text"
              bind:value={pastedText}
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
            />
          </div>
          <button
            type="submit"
            class="btn-pill btn-primary-tangerine"
            disabled={pastedText.trim().length === 0}
          >
            Ver la receta
          </button>
        </form>

        <div class="other-sources">
          <button
            type="button"
            class="btn-pill btn-neutral"
            onclick={() => fileInputEl?.click()}
          >
            Abrir un archivo
          </button>
          {#if canScanCodes}
            <button type="button" class="btn-pill btn-neutral" onclick={() => void startScanning()}>
              Leer un código
            </button>
          {:else if backend.readQrPhoto}
            <button type="button" class="btn-pill btn-neutral" onclick={() => codePhotoEl?.click()}>
              Leer un código
            </button>
          {/if}
        </div>
        {#if !canScanCodes && backend.readQrPhoto}
          <input
            bind:this={codePhotoEl}
            type="file"
            accept="image/*"
            capture="environment"
            hidden
            onchange={(e) => void handleCodePhoto(e)}
          />
        {/if}
        <input
          bind:this={fileInputEl}
          type="file"
          accept=".cocina,application/vnd.cocinametu.bundle,application/octet-stream"
          hidden
          onchange={(e) => void handleFilePick(e)}
        />
      {/if}
    {:else if step === 'passphrase'}
      <form class="paste-form" onsubmit={submitPassphrase}>
        <p class="lead">Escribe la contraseña que te ha dado quien te lo envió.</p>
        <div class="field">
          <label for="import-passphrase">Contraseña</label>
          <input
            id="import-passphrase"
            type="password"
            bind:value={passphrase}
            autocomplete="off"
          />
        </div>
        <div class="modal-actions">
          <button type="button" class="btn-pill btn-neutral" onclick={resetModal}>
            Volver
          </button>
          <button
            type="submit"
            class="btn-pill btn-primary-tangerine"
            disabled={!busy && passphrase.length === 0}
            aria-disabled={busy}
          >
            {busy ? 'Abriendo…' : 'Abrir archivo'}
          </button>
        </div>
      </form>
    {:else if step === 'review' && preview}
      {#if preview.bundle_title}
        <p class="bundle-title">{preview.bundle_title}</p>
      {/if}

      {#if pendingAfter > 0}
        <p class="lead pending-note">
          {pendingAfter === 1
            ? 'Cuando termines, quedará 1 aviso más por revisar.'
            : `Cuando termines, quedarán ${pendingAfter} avisos más por revisar.`}
        </p>
      {/if}

      <ul class="recipe-list">
        {#each preview.recipes as entry (entry.index)}
          <li class="recipe-row bento-card">
            <div class="recipe-summary">
              <div class="thumb">
                {#if entry.card.cover_data_url}
                  <img src={entry.card.cover_data_url} alt="" />
                {:else}
                  <CategoryIllustration category={entry.card.doc.category} size={44} />
                {/if}
              </div>
              <div class="recipe-text">
                <strong>{entry.card.doc.title}</strong>
                <span class="meta">
                  {entry.card.total_minutes > 0 ? `${entry.card.total_minutes} min · para` : 'Para'}
                  {entry.card.doc.servings_base}
                  {entry.card.doc.servings_base === 1 ? 'persona' : 'personas'}
                  {#if kcalByIndex[entry.index] !== undefined}
                    · {kcalByIndex[entry.index]} kcal por persona
                  {/if}
                </span>
              </div>
              {#if entry.conflict.kind === 'new'}
                <label class="save-check">
                  <input
                    type="checkbox"
                    aria-label="Guardar {entry.card.doc.title}"
                    checked={choices[entry.index] === 'save'}
                    onchange={(e) =>
                      setChoice(entry.index, e.currentTarget.checked ? 'save' : 'skip')}
                  />
                  <span>Guardar</span>
                </label>
              {/if}
            </div>

            {#if entry.conflict.kind === 'identical'}
              <p class="status-note badge-pill badge-mint">Ya tienes esta receta</p>
            {:else if entry.conflict.kind === 'changed'}
              <fieldset class="conflict-options">
                <legend>
                  Ya tienes «{entry.conflict.existing_title}», pero esta versión tiene cambios.
                  ¿Qué quieres hacer?
                </legend>
                <label>
                  <input
                    type="radio"
                    name="import-conflict-{entry.index}"
                    checked={choices[entry.index] === 'save_as_family_variant'}
                    onchange={() => setChoice(entry.index, 'save_as_family_variant')}
                  />
                  <span>
                    <strong>Guardar las dos</strong>
                    <small>Conservas tu receta y añades esta al lado.</small>
                  </span>
                </label>
                <label>
                  <input
                    type="radio"
                    name="import-conflict-{entry.index}"
                    checked={choices[entry.index] === 'update_existing'}
                    onchange={() => setChoice(entry.index, 'update_existing')}
                  />
                  <span>
                    <strong>Cambiar la mía por esta</strong>
                    <small>Esta receta sustituye a la tuya.</small>
                  </span>
                </label>
                <label>
                  <input
                    type="radio"
                    name="import-conflict-{entry.index}"
                    checked={choices[entry.index] === 'skip'}
                    onchange={() => setChoice(entry.index, 'skip')}
                  />
                  <span>
                    <strong>No guardarla</strong>
                    <small>Tu receta se queda como está.</small>
                  </span>
                </label>
              </fieldset>
            {/if}
          </li>
        {/each}
      </ul>

      {#if fromComputer && recipesToWrite === 0}
        <p class="lead">Si pulsas «{keepLabel}», no te lo volveremos a preguntar.</p>
      {/if}

      <div class="modal-actions">
        <button type="button" class="btn-pill btn-neutral" onclick={onClose}>Cancelar</button>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine"
          disabled={!busy && recipesToWrite === 0 && !fromComputer}
          aria-disabled={busy}
          onclick={() => void applyChoices()}
        >
          {#if busy}
            Guardando…
          {:else if recipesToWrite === 0}
            {fromComputer ? keepLabel : 'No hay nada que guardar'}
          {:else if recipesToWrite === 1}
            Guardar 1 receta
          {:else if recipesToWrite === preview.recipes.length}
            Guardar todas ({recipesToWrite})
          {:else}
            Guardar {recipesToWrite} recetas
          {/if}
        </button>
      </div>
    {:else if step === 'done' && result}
      <ul class="result-lines">
        {#each resultLines(result) as line (line)}
          <li>{line}</li>
        {/each}
      </ul>
      <div class="modal-actions">
        <button type="button" class="btn-pill btn-primary-tangerine" onclick={onClose}>
          {pendingAfter > 0 ? 'Ver el siguiente aviso' : 'Ver mis recetas'}
        </button>
      </div>
    {/if}

    <p class="visually-hidden" role="status">{announced}</p>

    {#if errorText}
      <p class="error-text" role="alert">{errorText}</p>
    {/if}
  </div>
</dialog>

<style>
  dialog.import-modal[open] .modal-inner {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  .modal-head {
    display: flex;
    justify-content: space-between;
    /* Con wrap-reverse, flex-end alinea arriba. */
    align-items: flex-end;
    /* Si el título no cabe al lado, «Cerrar» pasa a una línea encima. */
    flex-wrap: wrap-reverse;
    gap: 0.75rem;
  }

  /* Partir con guiones solo cuando la letra es grande respecto al ancho:
     con letra normal las líneas quedan enteras. */
  .modal-head,
  .recipe-row {
    container-type: inline-size;
  }

  @container (max-width: 12em) {
    .modal-head h1,
    .conflict-options {
      hyphens: auto;
    }
  }

  .modal-head h1:focus {
    outline: none;
  }

  .modal-head h1 {
    font-size: 1.35rem;
    line-height: 1.2;
    flex: 1 1 6em;
    min-inline-size: 0;
    margin: 0;
    overflow-wrap: anywhere;
  }

  .close-btn {
    flex: none;
    margin-inline-start: auto;
    border: 0;
    border-radius: var(--radius-pill);
    background: var(--bg-canvas);
    inline-size: 48px;
    block-size: 48px;
    cursor: pointer;
    font-weight: 800;
  }

  .lead {
    margin: 0;
    line-height: 1.45;
  }

  .paste-form {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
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

  .other-sources,
  .modal-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.6rem;
  }

  .modal-actions {
    justify-content: flex-end;
  }

  .modal-actions .btn-pill {
    max-inline-size: 100%;
    padding-inline: min(1.25rem, 18px);
    hyphens: auto;
    overflow-wrap: anywhere;
  }

  .other-sources .btn-pill {
    min-block-size: var(--target-min);
  }

  .camera-view {
    inline-size: 100%;
    max-block-size: 50dvh;
    border-radius: var(--radius-md);
    background: #000000;
    object-fit: cover;
  }

  .bundle-title {
    margin: 0;
    font-family: var(--font-display);
    font-size: 1.1rem;
    color: var(--color-berry-ink);
  }

  .recipe-list {
    list-style: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    overflow-y: auto;
  }

  .recipe-row {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    /* Con la letra muy grande los márgenes no crecen más, para dejar sitio a las palabras. */
    padding: min(0.75rem, 14px);
    border-radius: var(--radius-md);
    box-shadow: none;
    overflow-wrap: anywhere;
  }

  .recipe-summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.7rem;
  }

  .thumb {
    flex: none;
    inline-size: 56px;
    block-size: 56px;
    border-radius: var(--radius-sm);
    overflow: hidden;
    display: grid;
    place-items: center;
    background: var(--color-tangerine-soft);
  }

  .thumb img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  /* La base de 9rem hace que, en pantallas estrechas, «Guardar» baje a su propia línea
     en lugar de estrechar el título de la receta. */
  .recipe-text {
    flex: 1 1 9rem;
    min-inline-size: 0;
    display: flex;
    flex-direction: column;
  }

  .recipe-text strong {
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: 0.85rem;
    color: var(--text-secondary);
  }

  .save-check {
    flex: none;
    max-inline-size: 100%;
    margin-inline-start: auto;
    display: flex;
    /* Con la letra muy grande «Guardar» baja debajo de su casilla. */
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem;
    min-block-size: var(--target-min);
    cursor: pointer;
    font-weight: 700;
  }

  .save-check input,
  .conflict-options input {
    flex: none;
    inline-size: min(1.25rem, 32px);
    block-size: min(1.25rem, 32px);
    accent-color: var(--color-tangerine);
  }

  .status-note {
    align-self: flex-start;
    margin: 0;
  }

  .conflict-options {
    border: 0;
    padding: 0;
    margin: 0;
    /* Sin esto un `fieldset` no baja del ancho de su palabra más larga. */
    min-inline-size: 0;
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }

  .conflict-options legend {
    padding: 0;
    margin-block-end: 0.35rem;
    font-size: 0.9rem;
    font-weight: 700;
    color: var(--color-saffron-ink);
  }

  .conflict-options label {
    display: flex;
    align-items: flex-start;
    gap: min(0.6rem, 14px);
    min-block-size: var(--target-min);
    cursor: pointer;
  }

  .conflict-options input {
    margin-block-start: 0.2rem;
  }

  .conflict-options span {
    min-inline-size: 0;
    display: flex;
    flex-direction: column;
  }

  .conflict-options small {
    font-size: 0.85rem;
    color: var(--text-secondary);
  }

  .result-lines {
    margin: 0;
    padding-inline-start: 1.25rem;
    line-height: 1.6;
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
