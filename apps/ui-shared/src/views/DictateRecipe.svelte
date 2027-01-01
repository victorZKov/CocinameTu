<script lang="ts">
  import { untrack } from 'svelte';
  import PeopleStepper from '../components/PeopleStepper.svelte';
  import VoiceButton from '../components/VoiceButton.svelte';
  import type {
    Dictation,
    DictationDraft,
    DictationMark,
    DictationSection,
    RecipeCardItem,
    WrittenRecipe,
  } from '../types.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    voice: Dictation;
    step: number;
    onGo: (step: number) => void;
    onSaved: (item: RecipeCardItem) => void;
  }

  let { voice, step, onGo, onSaved }: Props = $props();

  // Las tres preguntas, la revisión y, aparte, contarla de corrido.
  const REVIEW = 3;
  const FREE = 4;
  const questions = [
    {
      section: 'title',
      field: 'title',
      ask: '¿Cómo se llama el plato?',
      example: 'Por ejemplo: «Lentejas de mamá»',
      rows: 2,
    },
    {
      section: 'ingredients',
      field: 'ingredients',
      ask: '¿Qué lleva y para cuántos es?',
      example: 'Por ejemplo: «Para cuatro personas, medio kilo de lentejas y dos zanahorias»',
      rows: 6,
    },
    {
      section: 'steps',
      field: 'steps',
      ask: '¿Cómo se hace?',
      example: 'Por ejemplo: «Primero picas la cebolla. Luego lo cueces todo cuarenta minutos»',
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
  let dictating = $state({ title: false, ingredients: false, steps: false, note: false });
  let busy = $derived(listening || Object.values(dictating).includes(true));
  let marks = $state.raw<DictationMark[]>([]);
  let draft = $state.raw<DictationDraft | null>(null);
  let looking = $state(true);
  let saving = $state(false);
  let error = $state('');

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

  function keep(section: DictationSection, text: string, confidence: number | null): void {
    said.push(text);
    void voice.keep(section, text, confidence).catch(() => undefined);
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

  function startAgain(): void {
    draft = null;
    void voice.clear(null).catch(() => undefined);
  }

  function forget(section: DictationSection, field: 'title' | 'ingredients' | 'steps'): void {
    fields[field] = '';
    void voice.clear(section).catch(() => undefined);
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
        ? fields.ingredients.trim() !== '' && fields.steps.trim() !== ''
        : question
          ? fields[question.field].trim() !== ''
          : false,
  );

  // Al llegar a la pantalla de corrido se empieza de nuevo.
  $effect(() => {
    if (step === FREE) untrack(() => (told = ''));
  });
</script>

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
  <button type="button" class="btn-pill btn-neutral wide" onclick={startAgain}>
    Borrarla y empezar otra
  </button>
{:else}
  <form class="page" onsubmit={submit}>
    {#if question}
      {#key step}
        <p class="lead">Pregunta {step + 1} de {questions.length}</p>
        <div class="field">
          <h1><label for="d-answer">{question.ask}</label></h1>
          <p class="lead">{question.example}</p>
        </div>
        <VoiceButton
          {voice}
          big
          section={question.section}
          label={fields[question.field] ? 'Añadir más' : 'Hablar'}
          value={fields[question.field]}
          onChange={(text) => (fields[question.field] = text)}
          onServings={setServings}
          onHeard={(text, confidence) => keep(question.section, text, confidence)}
          bind:busy={listening}
        />
        {#if fields[question.field] && !listening}
          <div class="field">
            <p class="lead">Si algo está mal, tócalo y corrígelo.</p>
            <textarea
              id="d-answer"
              rows={question.rows}
              bind:value={fields[question.field]}
            ></textarea>
          </div>
          {#if step === 1}
            <PeopleStepper value={fields.servings} onChange={setServings} />
          {/if}
          <button
            type="button"
            class="btn-pill btn-plain wide"
            onclick={() => forget(question.section, question.field)}
          >
            Borrar y decirlo otra vez
          </button>
        {/if}
      {/key}
    {:else if step === FREE}
      <h1><label for="d-told">Cuéntala como quieras</label></h1>
      <p class="lead">Di cómo se llama, qué lleva y cómo se hace. Nosotros la ordenamos.</p>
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
        <div class="field"><textarea id="d-told" rows="8" bind:value={told}></textarea></div>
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
      <div class="field">
        <label for="r-title">Nombre del plato</label>
        <input id="r-title" type="text" maxlength="140" bind:value={fields.title} />
        <VoiceButton
          {voice}
          section="title"
          label="Dictar otro nombre"
          value={fields.title}
          onChange={(t) => (fields.title = t)}
          bind:busy={dictating.title}
        />
      </div>
      <PeopleStepper value={fields.servings} onChange={setServings} />
      <div class="field">
        <label for="r-ing">Ingredientes, uno en cada línea</label>
        <textarea id="r-ing" rows="8" bind:value={fields.ingredients}></textarea>
        <VoiceButton
          {voice}
          section="ingredients"
          label="Dictar más"
          value={fields.ingredients}
          onChange={(t) => (fields.ingredients = t)}
          onServings={setServings}
          bind:busy={dictating.ingredients}
        />
      </div>
      <div class="field">
        <label for="r-steps">Pasos, uno en cada línea</label>
        <textarea id="r-steps" rows="10" bind:value={fields.steps}></textarea>
        <VoiceButton
          {voice}
          section="steps"
          label="Dictar más"
          value={fields.steps}
          onChange={(t) => (fields.steps = t)}
          bind:busy={dictating.steps}
        />
      </div>
      <div class="field">
        <label for="r-note">Truco (si tiene)</label>
        <textarea id="r-note" rows="2" bind:value={fields.note}></textarea>
        <VoiceButton
          {voice}
          section="note"
          label="Dictar el truco"
          value={fields.note}
          onChange={(t) => (fields.note = t)}
          bind:busy={dictating.note}
        />
      </div>
      {#if said.length > 0}
        <details>
          <summary>Ver lo que dije</summary>
          <p>{said.join(' ')}</p>
        </details>
      {/if}
    {/if}

    {#if error}<p class="error-text" role="alert">{error}</p>{/if}

    {#if !listening && (canContinue || step === REVIEW)}
      <button
        type="submit"
        class="btn-pill btn-primary-tangerine main-action"
        disabled={saving || busy || !canContinue}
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
