<script lang="ts">
  import { untrack } from 'svelte';
  import ConfirmDialog from '../components/ConfirmDialog.svelte';
  import PeopleStepper from '../components/PeopleStepper.svelte';
  import RecipeFields from '../components/RecipeFields.svelte';
  import VoiceButton from '../components/VoiceButton.svelte';
  import { focusHeading } from '../focusHeading.js';
  import type {
    Dictation,
    DictationDraft,
    DictationMark,
    DictationSection,
    RecetarioBackend,
    RecipeCardItem,
    WrittenRecipe,
  } from '../types.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    voice: Dictation;
    step: number;
    onGo: (step: number) => void;
    onSaved: (item: RecipeCardItem) => void;
  }

  let { backend, voice, step, onGo, onSaved }: Props = $props();

  // Las tres preguntas, la revisión y, aparte, contarla de corrido.
  const REVIEW = 3;
  const FREE = 4;
  const questions = [
    {
      section: 'title',
      field: 'title',
      ask: '¿Cómo se llama el plato?',
      example: 'Por ejemplo: «Lentejas de mamá»',
      need: 'Di el nombre para seguir.',
      rows: 2,
    },
    {
      section: 'ingredients',
      field: 'ingredients',
      ask: '¿Qué lleva y para cuántos es?',
      example: 'Por ejemplo: «Para cuatro personas, medio kilo de lentejas y dos zanahorias»',
      need: 'Di qué lleva para seguir.',
      rows: 6,
    },
    {
      section: 'steps',
      field: 'steps',
      ask: '¿Cómo se hace?',
      example: 'Por ejemplo: «Primero picas la cebolla. Luego lo cueces todo cuarenta minutos»',
      need: 'Di cómo se hace para seguir.',
      rows: 6,
    },
  ] as const;

  let fields = $state<WrittenRecipe>({
    title: '',
    servings: 4,
    ingredients: '',
    steps: '',
    note: '',
  });
  let servingsSaid = $state(false);
  let said = $state<string[]>([]);
  let told = $state('');
  let listening = $state(false);
  let dictating = $state(false);
  let busy = $derived(listening || dictating);
  let marks = $state.raw<DictationMark[]>([]);
  let draft = $state.raw<DictationDraft | null>(null);
  let looking = $state(true);
  let saving = $state(false);
  let error = $state('');
  let form = $state<ReturnType<typeof RecipeFields>>();

  let question = $derived(questions[step]);

  $effect(() => {
    void voice
      .draft()
      .then((found) => (draft = found))
      .catch(() => undefined)
      .finally(() => (looking = false));
  });

  $effect(() => {
    void step;
    error = '';
    window.scrollTo(0, 0);
  });

  let root = $state<HTMLElement>();
  let shownKey: string | undefined;

  // Cada pregunta nueva, cuando ya se sabe si había una receta a medias.
  $effect(() => {
    if (looking) return;
    const key = `${step}:${step === 0 && draft !== null}`;
    if (shownKey !== key) void focusHeading(root);
    shownKey = key;
  });

  $effect(() => {
    if (step !== REVIEW) return;
    const now = $state.snapshot(fields);
    const known = servingsSaid;
    const timer = setTimeout(() => {
      void voice.marks(now, known).then((next) => (marks = next));
    }, 250);
    return () => clearTimeout(timer);
  });

  function setServings(servings: number): void {
    fields.servings = servings;
    servingsSaid = true;
  }

  /** Los cambios del borrador se guardan de uno en uno y en el orden en que se han hecho. */
  let draftWrites: Promise<unknown> = Promise.resolve();

  function writeDraft(write: () => Promise<unknown>): void {
    draftWrites = draftWrites.then(write).catch(() => undefined);
  }

  /** Lo que se ha oído del nombre desde que se pulsó el micrófono. */
  let titleHeard: string[] = [];

  $effect(() => {
    if (listening) titleHeard = [];
  });

  function keep(section: DictationSection, text: string, confidence: number | null): void {
    said.push(text);
    if (section === 'title') titleHeard.push(text);
    writeDraft(() => voice.keep(section, text, confidence));
  }

  /** El nombre nuevo sustituye al anterior: en el borrador queda solo el que está en la casilla. */
  function setAnswer(entry: (typeof questions)[number], text: string): void {
    fields[entry.field] = text;
    if (entry.section !== 'title') return;
    const spoken = titleHeard.join(' ') || text;
    titleHeard = [];
    writeDraft(() => voice.clear('title'));
    writeDraft(() => voice.keep('title', spoken, null));
  }

  function continueDraft(): void {
    if (!draft) return;
    fields = { ...draft.fields };
    servingsSaid = draft.servings !== null;
    said = [draft.said];
    draft = null;
    const missing = questions.findIndex((entry) => !fields[entry.field].trim());
    if (missing !== 0) onGo(missing === -1 ? REVIEW : missing);
  }

  /** Borrado pendiente de confirmar: la receta a medias entera o la respuesta de una pregunta. */
  let erasing = $state<'draft' | 'answer' | null>(null);

  function erase(): void {
    if (erasing === 'draft') {
      draft = null;
      writeDraft(() => voice.clear(null));
    } else if (erasing === 'answer' && question) {
      const section = question.section;
      fields[question.field] = '';
      writeDraft(() => voice.clear(section));
    }
    erasing = null;
    // Los botones que abrieron la pregunta ya no están.
    void focusHeading(root);
  }

  async function arrange(): Promise<void> {
    saving = true;
    error = '';
    try {
      const next = await voice.arrange(told);
      fields = { ...next.fields };
      servingsSaid = next.servings !== null;
      onGo(REVIEW);
    } catch (err) {
      error = userMessage(err, 'No hemos podido ordenar lo que has dicho. Prueba otra vez.');
    } finally {
      saving = false;
    }
  }

  async function save(): Promise<void> {
    saving = true;
    error = '';
    try {
      if (form && !(await form.complete())) return;
      await draftWrites;
      onSaved(await voice.save($state.snapshot(fields)));
    } catch (err) {
      error = userMessage(err, 'No se ha podido guardar. Revisa los ingredientes y los pasos.');
    } finally {
      saving = false;
    }
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    if (busy || saving) return;
    if (step === REVIEW) void save();
    else if (step === FREE) void arrange();
    else onGo(step + 1);
  }

  let canContinue = $derived(
    step === FREE
      ? told.trim() !== ''
      : step === REVIEW
        ? // En la revisión, las casillas en blanco se señalan al guardar.
          true
        : question
          ? fields[question.field].trim() !== ''
          : false,
  );

  // Al llegar a la pantalla de corrido se empieza de nuevo.
  $effect(() => {
    if (step === FREE) untrack(() => (told = ''));
  });
</script>

<div class="page" bind:this={root}>
  {#if looking}
    <p class="lead" role="status">Un momento…</p>
  {:else if draft && step === 0}
    <h1>Tienes una receta a medias</h1>
    <blockquote>{draft.said}</blockquote>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={continueDraft}
    >
      Seguir con ella
    </button>
    <button type="button" class="btn-pill btn-neutral wide" onclick={() => (erasing = 'draft')}>
      Borrarla y empezar otra
    </button>
  {:else}
    <form class="page" novalidate onsubmit={submit}>
      {#if question}
        {#key step}
          <p id="d-count" class="lead">Pregunta {step + 1} de {questions.length}</p>
          <div class="field">
            <h1 aria-describedby="d-count"><label for="d-answer">{question.ask}</label></h1>
            <p id="d-example" class="lead">{question.example}</p>
          </div>
          <VoiceButton
            {voice}
            big
            section={question.section}
            label={!fields[question.field]
              ? 'Hablar'
              : question.section === 'title'
                ? 'Decirlo otra vez'
                : 'Añadir más'}
            value={fields[question.field]}
            onChange={(text) => setAnswer(question, text)}
            onServings={setServings}
            onHeard={(text, confidence) => keep(question.section, text, confidence)}
            bind:busy={listening}
          />
          {#if fields[question.field] && !listening}
            <div class="field">
              <p id="d-fix" class="lead">Si algo está mal, tócalo y corrígelo.</p>
              <textarea
                id="d-answer"
                required
                aria-describedby="d-example d-fix"
                rows={question.rows}
                bind:value={fields[question.field]}
              ></textarea>
            </div>
            {#if step === 1}
              <PeopleStepper value={fields.servings} onChange={setServings} />
            {/if}
            <!-- En el nombre basta con «Decirlo otra vez», que lo sustituye. -->
            {#if question.section !== 'title'}
              <button
                type="button"
                class="btn-pill btn-plain wide"
                onclick={() => (erasing = 'answer')}
              >
                Borrar y decirlo otra vez
              </button>
            {/if}
          {/if}
        {/key}
      {:else if step === FREE}
        <h1><label for="d-told">Cuéntala como quieras</label></h1>
        <p id="d-told-help" class="lead">Di cómo se llama, qué lleva y cómo se hace. Nosotros la ordenamos.</p>
        <VoiceButton
          {voice}
          big
          section="free"
          label={told ? 'Añadir más' : 'Hablar'}
          value={told}
          onChange={(text) => (told = text)}
          onHeard={(text, confidence) => keep('free', text, confidence)}
          bind:busy={listening}
        />
        {#if told && !listening}
          <div class="field">
            <textarea
              id="d-told"
              required
              aria-describedby="d-told-help"
              rows="8"
              bind:value={told}
            ></textarea>
          </div>
        {/if}
      {:else}
        <h1>¿Está bien?</h1>
        {#if marks.length > 0}
          <section class="missing" aria-labelledby="missing-title">
            <h2 id="missing-title">Nos falta saber</h2>
            <ul>
              {#each marks as mark, index (index)}<li>{mark.question}</li>{/each}
            </ul>
            <p>Si no lo sabes, guárdala igual.</p>
          </section>
        {/if}
        <RecipeFields
          bind:this={form}
          {backend}
          {voice}
          fresh
          bind:fields
          bind:dictating
          onServings={() => (servingsSaid = true)}
        />
        {#if said.length > 0}
          <details>
            <summary>Ver lo que dije</summary>
            <p>{said.join(' ')}</p>
          </details>
        {/if}
      {/if}

      {#if error}<p class="error-text" role="alert">{error}</p>{/if}

      {#if !listening && !canContinue && step !== REVIEW}
        <p class="lead">{question ? question.need : 'Cuenta la receta para seguir.'}</p>
      {/if}

      {#if !listening && (canContinue || step === REVIEW)}
        <button
          type="submit"
          class="btn-pill btn-primary-tangerine main-action"
          disabled={busy || !canContinue}
          aria-disabled={saving}
        >
          {#if saving}
            Un momento…
          {:else if step === REVIEW}
            Guardar la receta
          {:else}
            Siguiente
          {/if}
        </button>
      {/if}
      {#if step === 0 && !listening && !fields.title}
        <button type="button" class="btn-pill btn-plain wide" onclick={() => onGo(FREE)}>
          Prefiero contarla toda seguida
        </button>
      {/if}
    </form>
  {/if}

  <ConfirmDialog
    open={erasing !== null}
    question={erasing === 'draft' ? '¿Borrar la receta a medias?' : '¿Borrar lo que has dicho?'}
    detail="No se puede recuperar."
    yes="Sí, borrar"
    no="No borrar"
    onYes={erase}
    onNo={() => (erasing = null)}
  />
</div>

<style>
  blockquote {
    margin: 0;
    padding: 1rem 1.2rem;
    border-radius: var(--radius-md);
    background: var(--color-tangerine-soft);
    font-size: 1.15rem;
  }

  .missing {
    display: grid;
    gap: 0.5rem;
    padding: 1rem 1.2rem;
    border-radius: var(--radius-md);
    background: var(--color-saffron-soft);
  }

  .missing ul {
    margin: 0;
    padding-inline-start: 1.3rem;
    font-size: 1.1rem;
    font-weight: 700;
  }

  summary {
    min-block-size: 3rem;
    font-weight: 700;
    cursor: pointer;
  }
</style>
