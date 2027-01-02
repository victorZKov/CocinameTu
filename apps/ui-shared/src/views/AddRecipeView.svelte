<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import Icon, { type IconName } from '../components/Icon.svelte';
  import PeopleStepper from '../components/PeopleStepper.svelte';
  import RecipeFields from '../components/RecipeFields.svelte';
  import VoiceButton from '../components/VoiceButton.svelte';
  import { focusHeading } from '../focusHeading.js';
  import { photoToJpeg } from '../photo.js';
  import type {
    AddWay,
    Dictation,
    ParsedRecipeDraft,
    RecetarioBackend,
    RecipeCardItem,
    WrittenRecipe,
  } from '../types.js';
  import { userMessage } from '../userMessage.js';
  import DictateRecipe from './DictateRecipe.svelte';

  interface Props {
    backend: RecetarioBackend;
    /** Dictado, si el móvil puede escuchar. */
    voice: Dictation | null;
    ways: AddWay[];
    way: AddWay | undefined;
    step: number;
    onGo: (way: AddWay, step: number) => void;
    onReceive: () => void;
    onBack: () => void;
    onSaved: (item: RecipeCardItem) => void;
  }

  let { backend, voice, ways, way, step, onGo, onReceive, onBack, onSaved }: Props = $props();

  const wayRow: Record<AddWay, { title: string; hint: string; icon: IconName }> = {
    speak: { title: 'Dictarla', hint: 'La cuentas y la escribimos nosotros', icon: 'mic' },
    photo: {
      title: 'Con una foto',
      hint: 'De una libreta, un libro o un recorte',
      icon: 'camera',
    },
    write: { title: 'Escribirla', hint: 'Te preguntamos poco a poco', icon: 'write' },
    web: { title: 'De internet', hint: 'De una página de recetas', icon: 'web' },
    paste: { title: 'Pegar texto', hint: 'Si la tienes copiada de otro sitio', icon: 'paste' },
  };
  const NOT_UNDERSTOOD =
    'No encontramos los ingredientes ni los pasos. Escribe «Ingredientes» antes de la lista y «Preparación» antes de los pasos.';
  const WRITE_STEPS = 5;

  let text = $state('');
  let address = $state('');
  let written = $state<WrittenRecipe>({
    title: '',
    servings: 4,
    ingredients: '',
    steps: '',
    note: '',
  });
  let busy = $state(false);
  let listening = $state(false);
  let error = $state('');
  let form = $state<ReturnType<typeof RecipeFields>>();
  let draft = $state<ParsedRecipeDraft | null>(null);
  let draftFields = $state<WrittenRecipe>({
    title: '',
    servings: 4,
    ingredients: '',
    steps: '',
    note: '',
  });

  $effect(() => {
    void way;
    void step;
    error = '';
    draft = null;
    window.scrollTo(0, 0);
  });

  let root = $state<HTMLElement>();
  let shownKey: string | undefined;

  // Al cambiar de pregunta, o al aparecer la revisión. El dictado lo hace en su propio componente.
  $effect(() => {
    const key = `${way}:${step}:${draft !== null}`;
    if (shownKey !== undefined && shownKey !== key && way !== 'speak') void focusHeading(root);
    shownKey = key;
  });

  let canContinue = $derived(
    way !== 'write' ||
      [
        written.title.trim() !== '',
        true,
        written.ingredients.trim() !== '',
        written.steps.trim() !== '',
        true,
        // En el repaso, las casillas en blanco se señalan al guardar.
        true,
      ][step] === true,
  );

  async function save(fallback: string, action: () => Promise<RecipeCardItem>): Promise<void> {
    busy = true;
    error = '';
    try {
      onSaved(await action());
    } catch (err) {
      error = userMessage(err, fallback);
    } finally {
      busy = false;
    }
  }

  async function readPhoto(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file || !backend.recognizePhoto || busy) return;
    busy = true;
    error = '';
    try {
      const jpeg = await photoToJpeg(file, 2400);
      const read = await backend.recognizePhoto(jpeg.split(',')[1] ?? '');
      text = text.trim() ? `${text.trim()}\n${read}` : read;
      if (step === 0) onGo('photo', 1);
    } catch (err) {
      error = userMessage(err, 'No se ha podido leer la foto. Prueba otra vez.');
    } finally {
      busy = false;
    }
  }

  function holdWhileBusy(event: MouseEvent): void {
    if (busy) event.preventDefault();
  }

  async function previewParsed(
    fallback: string,
    action: () => Promise<ParsedRecipeDraft>,
  ): Promise<void> {
    busy = true;
    error = '';
    try {
      const parsed = await action();
      draftFields = await backend.draftFields(parsed.doc);
      draft = parsed;
      window.scrollTo(0, 0);
    } catch (err) {
      error = userMessage(err, fallback);
    } finally {
      busy = false;
    }
  }

  /** Con `busy` desde ya, una segunda pulsación no guarda la receta dos veces. */
  async function complete(): Promise<boolean> {
    if (!form) return true;
    busy = true;
    try {
      return await form.complete();
    } finally {
      busy = false;
    }
  }

  async function saveDraft(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!draft || busy || listening) return;
    if (!(await complete())) return;
    const { doc, source_type, extraction_engine } = draft;
    await save('No se ha podido guardar. Revisa los ingredientes y los pasos.', async () =>
      backend.saveRecipe(
        await backend.rebuildDraft($state.snapshot(draftFields), doc),
        source_type,
        extraction_engine,
      ),
    );
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy || listening || !canContinue) return;
    if (way === 'write') {
      if (step === WRITE_STEPS && !(await complete())) return;
      // Tras las preguntas viene el repaso.
      if (step < WRITE_STEPS) onGo('write', step + 1);
      else
        void save('No se ha podido guardar. Revisa el nombre, los ingredientes y los pasos.', () =>
          backend.saveWrittenRecipe(written, null),
        );
    } else if (way === 'web') {
      void previewParsed('No hemos encontrado una receta en esa página.', () =>
        backend.parseHtml(address.trim()),
      );
    } else {
      void previewParsed(NOT_UNDERSTOOD, () => backend.parseCapture(text.trim()));
    }
  }
</script>

<div class="page" bind:this={root}>
  <BackHeader {onBack} />
  <p class="visually-hidden" role="status">
    {#if busy}
      {draft ? 'Guardando…' : way === 'photo' && step === 0 ? 'Leyendo la receta…' : 'Un momento…'}
    {/if}
  </p>

  {#if way === undefined}
    <h1>¿Cómo quieres añadirla?</h1>
    <ul class="rows">
      {#each ways as option (option)}
        <li>
          <button type="button" class="row" onclick={() => onGo(option, 0)}>
            <span class="row-icon"><Icon name={wayRow[option].icon} size={30} /></span>
            <span class="row-text">
              <strong>{wayRow[option].title}</strong>
              <small>{wayRow[option].hint}</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
      {/each}
      <li>
        <button type="button" class="row" onclick={onReceive}>
          <span class="row-icon"><Icon name="inbox" size={30} /></span>
          <span class="row-text">
            <strong>Me la han enviado</strong>
            <small>Por WhatsApp, por correo o en un archivo</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
    </ul>
  {:else if way === 'speak' && voice}
    <DictateRecipe {backend} {voice} {step} onGo={(next) => onGo('speak', next)} {onSaved} />
  {:else if way === 'photo' && step === 0}
    {#if !backend.recognizePhoto}
      <h1>Lectura de fotos no disponible aquí</h1>
      <p class="lead">
        El reconocimiento de texto en fotos funciona en iPhone y Android. En este dispositivo puedes
        pegar el texto de la receta{backend.canImportLinks ? ' o importarla desde una página web' : ''}.
      </p>
      <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={() => onGo('paste', 0)}>
        Pegar texto
      </button>
      {#if backend.canImportLinks}
        <button type="button" class="btn-pill btn-plain wide" onclick={() => onGo('web', 0)}>
          Importar de internet
        </button>
      {/if}
    {:else}
      <h1>Haz una foto a la receta</h1>
      <p class="lead">Con buena luz y que se vea la hoja entera. Nosotros copiamos el texto.</p>
      {#if busy}<p class="reading">Leyendo la receta…</p>{/if}
      <label class="btn-pill btn-primary-tangerine main-action photo-button">
        <Icon name="camera" />
        Hacer la foto
        <input
          type="file"
          accept="image/*"
          capture="environment"
          aria-disabled={busy}
          onclick={holdWhileBusy}
          onchange={readPhoto}
        />
      </label>
      <label class="btn-pill btn-plain wide photo-button">
        Usar una foto que ya tengo
        <input
          type="file"
          accept="image/*"
          aria-disabled={busy}
          onclick={holdWhileBusy}
          onchange={readPhoto}
        />
      </label>
      {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    {/if}
  {:else if draft}
    <form class="page" novalidate onsubmit={saveDraft}>
      <h1>Revisa la receta antes de guardar</h1>
      <RecipeFields
        bind:this={form}
        {backend}
        {voice}
        fresh
        bind:fields={draftFields} bind:dictating={listening} />

      {#if error}<p class="error-text" role="alert">{error}</p>{/if}

      <button type="submit" class="btn-pill btn-primary-tangerine main-action" aria-disabled={busy}>
        {busy ? 'Guardando…' : 'Guardar la receta'}
      </button>
      <button
        type="button"
        class="btn-pill btn-plain wide"
        aria-disabled={busy}
        onclick={() => {
          if (busy) return;
          draft = null;
          error = '';
        }}
      >
        Volver a editar
      </button>
    </form>
  {:else}
    <form class="page" novalidate onsubmit={submit}>
      {#if way === 'write'}
        {#if step < WRITE_STEPS}
          <p id="w-count" class="lead">Paso {step + 1} de {WRITE_STEPS}</p>
        {/if}
        {#if step === 0}
          <div class="field">
            <h1 aria-describedby="w-count"><label for="w-title">¿Cómo se llama el plato?</label></h1>
            <input
              id="w-title"
              type="text"
              maxlength="140"
              required
              aria-describedby="w-title-help w-title-need"
              bind:value={written.title}
            />
            <small id="w-title-help" class="lead">Por ejemplo: Lentejas de mamá</small>
            {#if !written.title.trim()}
              <p id="w-title-need" class="lead">Escribe el nombre para seguir.</p>
            {/if}
            {#if voice}
              <VoiceButton
              {voice}
              section="title"
              value={written.title}
              onChange={(text) => (written.title = text)}
              bind:busy={listening}
            />
            {/if}
          </div>
        {:else if step === 1}
          <h1 aria-describedby="w-count">¿Para cuántas personas es?</h1>
          <PeopleStepper value={written.servings} onChange={(n) => (written.servings = n)} />
        {:else if step === 2}
          <div class="field">
            <h1 aria-describedby="w-count"><label for="w-ing">¿Qué ingredientes lleva?</label></h1>
            <p id="w-ing-help" class="lead">Escribe uno en cada línea.</p>
            <textarea
              id="w-ing"
              required
              aria-describedby="w-ing-help w-ing-need"
              rows="8"
              placeholder={'300 g de lentejas\n2 zanahorias\n1 cebolla'}
              bind:value={written.ingredients}
            ></textarea>
            {#if !written.ingredients.trim()}
              <p id="w-ing-need" class="lead">Escribe los ingredientes para seguir.</p>
            {/if}
            {#if voice}
              <VoiceButton
              {voice}
              section="ingredients"
              value={written.ingredients}
              onChange={(text) => (written.ingredients = text)}
              onServings={(n) => (written.servings = n)}
              bind:busy={listening}
            />
            {/if}
          </div>
        {:else if step === 3}
          <div class="field">
            <h1 aria-describedby="w-count"><label for="w-steps">¿Cómo se hace?</label></h1>
            <p id="w-steps-help" class="lead">Escribe un paso en cada línea.</p>
            <textarea
              id="w-steps"
              required
              aria-describedby="w-steps-help w-steps-need"
              rows="8"
              placeholder={'Picar la cebolla\nCocer todo 40 minutos'}
              bind:value={written.steps}
            ></textarea>
            {#if !written.steps.trim()}
              <p id="w-steps-need" class="lead">Escribe los pasos para seguir.</p>
            {/if}
            {#if voice}
              <VoiceButton
              {voice}
              section="steps"
              value={written.steps}
              onChange={(text) => (written.steps = text)}
              bind:busy={listening}
            />
            {/if}
          </div>
        {:else if step === 4}
          <div class="field">
            <h1 aria-describedby="w-count"><label for="w-note">¿Tiene algún truco?</label></h1>
            <p id="w-note-help" class="lead">Si no tiene, sigue sin más.</p>
            <textarea id="w-note" aria-describedby="w-note-help" rows="3" bind:value={written.note}></textarea>
            {#if voice}
              <VoiceButton
              {voice}
              section="note"
              value={written.note}
              onChange={(text) => (written.note = text)}
              bind:busy={listening}
            />
            {/if}
          </div>
        {:else}
          <h1>¿Está bien?</h1>
          <RecipeFields
            bind:this={form}
            {backend}
            {voice}
            fresh
            bind:fields={written} bind:dictating={listening} />
        {/if}
      {:else if way === 'web'}
        <div class="field">
          <h1><label for="w-web">Pega aquí la dirección de la página</label></h1>
          <p id="w-web-help" class="lead">Es lo que sale arriba del todo en el navegador.</p>
          <input
            id="w-web"
            required
            aria-describedby="w-web-help w-web-need"
            type="text"
            inputmode="url"
            autocapitalize="off"
            autocomplete="off"
            bind:value={address}
          />
          {#if !address.trim()}
            <p id="w-web-need" class="lead">Pega la dirección para seguir.</p>
          {/if}
        </div>
      {:else}
        <div class="field">
          <h1>
            <label for="w-text">
              {way === 'photo' ? '¿Está bien copiada?' : 'Pega aquí la receta'}
            </label>
          </h1>
          <p id="w-text-help" class="lead">
            {way === 'photo'
              ? 'Si hay algo mal, tócalo y corrígelo.'
              : 'Con sus ingredientes y sus pasos.'}
          </p>
          <textarea
            id="w-text"
            required
            aria-describedby="w-text-help w-text-need"
            rows="12"
            bind:value={text}
          ></textarea>
          {#if !text.trim()}
            <p id="w-text-need" class="lead">
              {way === 'photo' ? 'Escribe la receta para seguir.' : 'Pega la receta para seguir.'}
            </p>
          {/if}
        </div>
      {/if}

      {#if error}<p class="error-text" role="alert">{error}</p>{/if}

      <button
        type="submit"
        class="btn-pill btn-primary-tangerine main-action"
        aria-disabled={busy}
        disabled={listening ||
          !canContinue ||
          (way === 'web' && !address.trim()) ||
          ((way === 'photo' || way === 'paste') && !text.trim())}
      >
        {#if busy}
          Un momento…
        {:else if way === 'write' && step < WRITE_STEPS}
          Siguiente
        {:else if way === 'write'}
          Guardar la receta
        {:else}
          Revisar la receta
        {/if}
      </button>

      {#if way === 'photo'}
        <label class="btn-pill btn-plain wide photo-button">
          Falta un trozo: hacer otra foto
          <input
            type="file"
            accept="image/*"
            capture="environment"
            aria-disabled={busy}
            onclick={holdWhileBusy}
            onchange={readPhoto}
          />
        </label>
      {/if}
    </form>
  {/if}
</div>

<style>
  .reading {
    padding: 1.4rem;
    border-radius: var(--radius-md);
    background: var(--color-tangerine-soft);
    font-size: 1.15rem;
    font-weight: 700;
    text-align: center;
  }
</style>
