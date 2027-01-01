<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import Icon, { type IconName } from '../components/Icon.svelte';
  import PeopleStepper from '../components/PeopleStepper.svelte';
  import VoiceButton from '../components/VoiceButton.svelte';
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
    'No distinguimos los ingredientes o los pasos. Revisa el texto y prueba otra vez.';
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
  let draft = $state<ParsedRecipeDraft | null>(null);
  let draftNote = $state('');

  $effect(() => {
    void way;
    void step;
    error = '';
    draft = null;
    draftNote = '';
    window.scrollTo(0, 0);
  });

  let canContinue = $derived(
    way !== 'write' ||
      [
        written.title.trim() !== '',
        true,
        written.ingredients.trim() !== '',
        written.steps.trim() !== '',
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
    if (!file || !backend.recognizePhoto) return;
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

  async function previewParsed(
    fallback: string,
    action: () => Promise<ParsedRecipeDraft>,
  ): Promise<void> {
    busy = true;
    error = '';
    try {
      const parsed = await action();
      draft = parsed;
      draftNote = parsed.doc.author_note ?? '';
      window.scrollTo(0, 0);
    } catch (err) {
      error = userMessage(err, fallback);
    } finally {
      busy = false;
    }
  }

  async function saveDraft(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!draft || busy) return;
    const currentDraft = draft;
    const cleanedIngredients = currentDraft.doc.ingredients
      .map((ing) => ({ ...ing, display_text: ing.display_text.trim() }))
      .filter((ing) => ing.display_text !== '');
    const cleanedSteps = currentDraft.doc.steps
      .map((s) => ({ ...s, instruction: s.instruction.trim() }))
      .filter((s) => s.instruction !== '')
      .map((s, idx) => ({ ...s, step_number: idx + 1 }));

    const docToSave = {
      ...currentDraft.doc,
      title: currentDraft.doc.title.trim(),
      author_note: draftNote.trim() ? draftNote.trim() : null,
      ingredients: cleanedIngredients,
      steps: cleanedSteps,
    };

    await save('Los datos de la receta no son válidos. Revísalos antes de guardar.', () =>
      backend.saveRecipe(docToSave, currentDraft.source_type, currentDraft.extraction_engine),
    );
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    if (busy || listening || !canContinue) return;
    if (way === 'write') {
      if (step < WRITE_STEPS - 1) onGo('write', step + 1);
      else void save(NOT_UNDERSTOOD, () => backend.saveWrittenRecipe(written, null));
    } else if (way === 'web') {
      void previewParsed('No hemos encontrado una receta en esa página.', () =>
        backend.parseHtml(address.trim()),
      );
    } else {
      void previewParsed(NOT_UNDERSTOOD, () => backend.parseCapture(text.trim()));
    }
  }
</script>

<div class="page">
  <BackHeader {onBack} />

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
    <DictateRecipe {voice} {step} onGo={(next) => onGo('speak', next)} {onSaved} />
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
      {#if busy}
        <p class="reading" role="status">Leyendo la receta…</p>
      {:else}
        <label class="btn-pill btn-primary-tangerine main-action photo-button">
          <Icon name="camera" />
          Hacer la foto
          <input type="file" accept="image/*" capture="environment" onchange={readPhoto} />
        </label>
        <label class="btn-pill btn-plain wide photo-button">
          Usar una foto que ya tengo
          <input type="file" accept="image/*" onchange={readPhoto} />
        </label>
      {/if}
      {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    {/if}
  {:else if draft}
    <form class="page" onsubmit={saveDraft}>
      <h1>Revisa la receta antes de guardar</h1>
      <p class="lead">
        {Math.round(draft.nutrition.kcal)} kcal por ración{draft.nutrition.dietary_badges.length > 0
          ? ` · ${draft.nutrition.dietary_badges.join(' · ')}`
          : ''}
      </p>

      <div class="field">
        <label for="d-title">Nombre del plato</label>
        <input id="d-title" type="text" required maxlength="140" bind:value={draft.doc.title} />
      </div>

      <PeopleStepper
        value={draft.doc.servings_base}
        onChange={(n) => {
          if (draft) draft = { ...draft, doc: { ...draft.doc, servings_base: n } };
        }}
      />

      <div class="field">
        <h2>Ingredientes</h2>
        {#each draft.doc.ingredients as ing (ing.id)}
          <input
            type="text"
            aria-label={`Ingrediente ${ing.display_text}`}
            bind:value={ing.display_text}
          />
        {/each}
      </div>

      <div class="field">
        <h2>Pasos</h2>
        {#each draft.doc.steps as stepItem (stepItem.step_number)}
          <textarea
            rows="2"
            aria-label={`Paso ${stepItem.step_number}`}
            bind:value={stepItem.instruction}
          ></textarea>
        {/each}
      </div>

      <div class="field">
        <label for="d-note">Truco (si tiene)</label>
        <textarea id="d-note" rows="2" bind:value={draftNote}></textarea>
      </div>

      {#if error}<p class="error-text" role="alert">{error}</p>{/if}

      <button type="submit" class="btn-pill btn-primary-tangerine main-action" disabled={busy}>
        {busy ? 'Guardando…' : 'Guardar la receta'}
      </button>
      <button
        type="button"
        class="btn-pill btn-plain wide"
        disabled={busy}
        onclick={() => {
          draft = null;
          error = '';
        }}
      >
        Volver a editar
      </button>
    </form>
  {:else}
    <form class="page" onsubmit={submit}>
      {#if way === 'write'}
        <p class="lead">Paso {step + 1} de {WRITE_STEPS}</p>
        {#if step === 0}
          <div class="field">
            <h1><label for="w-title">¿Cómo se llama el plato?</label></h1>
            <input id="w-title" type="text" maxlength="140" bind:value={written.title} />
            <small class="lead">Por ejemplo: Lentejas de mamá</small>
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
          <h1>¿Para cuántas personas es?</h1>
          <PeopleStepper value={written.servings} onChange={(n) => (written.servings = n)} />
        {:else if step === 2}
          <div class="field">
            <h1><label for="w-ing">¿Qué ingredientes lleva?</label></h1>
            <p class="lead">Escribe uno en cada línea.</p>
            <textarea
              id="w-ing"
              rows="8"
              placeholder={'300 g de lentejas\n2 zanahorias\n1 cebolla'}
              bind:value={written.ingredients}
            ></textarea>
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
            <h1><label for="w-steps">¿Cómo se hace?</label></h1>
            <p class="lead">Escribe un paso en cada línea.</p>
            <textarea
              id="w-steps"
              rows="8"
              placeholder={'Picar la cebolla\nCocer todo 40 minutos'}
              bind:value={written.steps}
            ></textarea>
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
        {:else}
          <div class="field">
            <h1><label for="w-note">¿Tiene algún truco?</label></h1>
            <p class="lead">Si no tiene, guárdala sin más.</p>
            <textarea id="w-note" rows="3" bind:value={written.note}></textarea>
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
        {/if}
      {:else if way === 'web'}
        <div class="field">
          <h1><label for="w-web">Pega aquí la dirección de la página</label></h1>
          <p class="lead">Es lo que sale arriba del todo en el navegador.</p>
          <input
            id="w-web"
            type="text"
            inputmode="url"
            autocapitalize="off"
            autocomplete="off"
            bind:value={address}
          />
        </div>
      {:else}
        <div class="field">
          <h1>
            <label for="w-text">
              {way === 'photo' ? '¿Está bien copiada?' : 'Pega aquí la receta'}
            </label>
          </h1>
          <p class="lead">
            {way === 'photo'
              ? 'Si hay algo mal, tócalo y corrígelo.'
              : 'Con sus ingredientes y sus pasos.'}
          </p>
          <textarea id="w-text" rows="12" bind:value={text}></textarea>
        </div>
      {/if}

      {#if error}<p class="error-text" role="alert">{error}</p>{/if}

      <button
        type="submit"
        class="btn-pill btn-primary-tangerine main-action"
        disabled={busy ||
          listening ||
          !canContinue ||
          (way === 'web' && !address.trim()) ||
          ((way === 'photo' || way === 'paste') && !text.trim())}
      >
        {#if busy}
          Un momento…
        {:else if way === 'write' && step < WRITE_STEPS - 1}
          Siguiente
        {:else if way === 'write'}
          Guardar la receta
        {:else}
          Revisar la receta
        {/if}
      </button>

      {#if way === 'photo' && !busy}
        <label class="btn-pill btn-plain wide photo-button">
          Falta un trozo: hacer otra foto
          <input type="file" accept="image/*" capture="environment" onchange={readPhoto} />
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
