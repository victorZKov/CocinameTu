<script lang="ts">
  import { tick } from 'svelte';
  import { deliverFile } from '../browserFiles.js';
  import BackHeader from '../components/BackHeader.svelte';
  import Icon from '../components/Icon.svelte';
  import type {
    AppView,
    BindingType,
    BookPreviewState,
    CompiledBookDownload,
    RecetarioBackend,
    RecipeCardItem,
  } from '../types.js';
  import { userMessage } from '../userMessage.js';

  type Panel = Extract<AppView, { name: 'book' }>['panel'];

  interface Props {
    backend: RecetarioBackend;
    recipes: RecipeCardItem[];
    panel: Panel;
    onGo: (panel: Panel) => void;
    onBack: () => void;
    onAdd: () => void;
  }

  let { backend, recipes, panel, onGo, onBack, onAdd }: Props = $props();

  const covers: Array<{ id: BindingType; title: string; hint: string }> = [
    { id: 'hardcover', title: 'Tapa dura', hint: 'La más resistente. Buena para regalar' },
    { id: 'paperback', title: 'Tapa blanda', hint: 'Más ligera' },
    { id: 'coil', title: 'Con espiral', hint: 'Se queda abierto en la cocina' },
  ];

  let book = $state<BookPreviewState>({
    title: 'Las recetas de nuestra familia',
    subtitle: 'Recetas de casa',
    dedication: '',
    binding_type: 'hardcover',
    trim_size: 'editorial_170x240',
    paper_ppi: 400,
    template_style: 'classic_family',
    estimated_pages: 0,
    spine_width_mm: 0,
    gutter_mm: 0,
    chapters: [],
    audited_photos: 0,
    minimum_observed_dpi: null,
    all_photos_pass_dpi: true,
    dpi_warnings: [],
  });
  let files = $state<CompiledBookDownload | null>(null);
  let busy = $state(false);
  let error = $state('');
  let savedPath = $state<string | null>(null);

  let count = $derived(book.chapters.reduce((sum, chapter) => sum + chapter.recipe_ids.length, 0));

  function spec() {
    const { title, subtitle, dedication, binding_type, trim_size, paper_ppi, template_style } = book;
    return { title, subtitle, dedication, binding_type, trim_size, paper_ppi, template_style };
  }

  let loaded = false;
  $effect(() => {
    if (loaded || recipes.length === 0) return;
    loaded = true;
    void refresh();
  });

  async function refresh(): Promise<void> {
    error = '';
    try {
      book = await backend.previewBookStudio(
        spec(),
        book.chapters.length > 0 ? $state.snapshot(book.chapters) : undefined,
      );
    } catch (err) {
      error = userMessage(err, 'No se ha podido preparar el libro.');
    }
  }

  /** Posición nueva de la última parte movida, para quien no ve la lista. */
  let movedNotice = $state('');
  let chapterList = $state<HTMLOListElement>();
  $effect(() => {
    void panel;
    movedNotice = '';
  });

  async function moveUp(position: number): Promise<void> {
    const next = [...book.chapters];
    const [moved] = next.splice(position, 1);
    if (!moved) return;
    next.splice(position - 1, 0, moved);
    book.chapters = next;
    movedNotice = `${moved.title}, ahora en la posición ${position}`;
    // Al reordenar se pierde el foco. La primera parte no tiene botón: el foco va a su fila.
    await tick();
    const row = chapterList?.children[position - 1] as HTMLElement | undefined;
    (row?.querySelector('button') ?? row)?.focus();
  }

  async function make(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    savedPath = null;
    try {
      files = await backend.compileBookPdfs(spec(), $state.snapshot(book.chapters));
      onGo('done');
    } catch (err) {
      error = userMessage(err, 'No se ha podido hacer el libro. Prueba otra vez.');
    } finally {
      busy = false;
    }
  }

  async function deliver(filename: string, bytes: string): Promise<void> {
    error = '';
    savedPath = null;
    try {
      const result = await deliverFile(backend, filename, bytes, 'application/pdf');
      if (result.saved) {
        savedPath = result.savedPath;
      }
    } catch (err) {
      error = userMessage(err, 'No se ha podido guardar el archivo.');
    }
  }
</script>

<div class="page">
  {#if recipes.length === 0}
    <h1>El libro de tu familia</h1>
    <p class="lead">Cuando tengas recetas guardadas, aquí podrás hacer un libro con ellas.</p>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onAdd}>
      Añadir una receta
    </button>
  {:else if panel === 'text'}
    <BackHeader {onBack} />
    <h1>Título y dedicatoria</h1>
    <div class="field">
      <label for="b-title">Título del libro</label>
      <input
        id="b-title"
        type="text"
        maxlength="80"
        required
        aria-describedby="b-title-need"
        bind:value={book.title}
      />
      {#if !book.title.trim()}
        <p id="b-title-need" class="lead">Escribe el título para seguir.</p>
      {/if}
    </div>
    <div class="field">
      <label for="b-sub">Debajo del título</label>
      <input id="b-sub" type="text" maxlength="100" bind:value={book.subtitle} />
    </div>
    <div class="field">
      <label for="b-ded">Dedicatoria (si quieres)</label>
      <textarea id="b-ded" rows="3" bind:value={book.dedication}></textarea>
    </div>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      disabled={!book.title.trim()}
      onclick={onBack}
    >
      Listo
    </button>
  {:else if panel === 'cover'}
    <BackHeader {onBack} />
    <h1>¿Qué tapa quieres?</h1>
    <ul class="rows">
      {#each covers as option (option.id)}
        <li>
          <button
            type="button"
            class="row"
            aria-pressed={book.binding_type === option.id}
            onclick={() => {
              book.binding_type = option.id;
              book.template_style = option.id === 'coil' ? 'kitchen_coil' : 'classic_family';
              onBack();
            }}
          >
            <span class="row-text">
              <strong>{option.title}</strong>
              <small>{option.hint}</small>
            </span>
            {#if book.binding_type === option.id}
              <span class="row-icon"><Icon name="check" /></span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>
  {:else if panel === 'chapters'}
    <BackHeader {onBack} />
    <h1>Orden de las partes</h1>
    <ol class="rows" bind:this={chapterList}>
      {#each book.chapters as chapter, i (chapter.title)}
        <li class="row chapter" tabindex="-1">
          <span class="row-text">
            <strong>{i + 1}. {chapter.title}</strong>
            <small>
              {chapter.recipe_ids.length === 1 ? '1 receta' : `${chapter.recipe_ids.length} recetas`}
            </small>
          </span>
          {#if i > 0}
            <button
              type="button"
              class="btn-pill btn-neutral"
              aria-label="Poner antes «{chapter.title}»"
              onclick={() => void moveUp(i)}
            >
              Poner antes
            </button>
          {/if}
        </li>
      {/each}
    </ol>
    <p class="visually-hidden" role="status">{movedNotice}</p>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
      Listo
    </button>
  {:else if panel === 'done' && files}
    <BackHeader {onBack} />
    <h1>Tu libro está hecho</h1>
    <p>
      Son dos archivos: las páginas y la tapa. Llévalos o envíalos a una imprenta y pídeles que lo
      encuadernen.
    </p>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => files && void deliver('libro-paginas.pdf', files.interior_pdf_b64)}
    >
      Guardar las páginas
    </button>
    <button
      type="button"
      class="btn-pill btn-neutral main-action"
      onclick={() => files && void deliver('libro-tapa.pdf', files.cover_pdf_b64)}
    >
      Guardar la tapa
    </button>
    <p class={savedPath ? 'notice' : 'visually-hidden'} role="status">
      {#if savedPath}Guardado en: <span class="path-text">{savedPath}</span>{/if}
    </p>
  {:else}
    <h1>El libro de tu familia</h1>
    <div class="book" aria-hidden="true">
      <strong>{book.title}</strong>
      <span>{book.subtitle}</span>
    </div>
    <p class="lead center">
      Con {count === 1 ? 'tu receta' : `tus ${count} recetas`}, para llevarlo a una imprenta.
    </p>
    {#each book.dpi_warnings as warning (warning.recipe_id)}
      <p class="notice">{warning.message_es}</p>
    {/each}
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      disabled={count === 0}
      aria-disabled={busy}
      onclick={() => void make()}
    >
      {busy ? 'Haciendo el libro…' : 'Hacer el libro'}
    </button>
    <ul class="rows">
      <li>
        <button type="button" class="row" onclick={() => onGo('text')}>
          <span class="row-text">
            <strong>Título y dedicatoria</strong><small>{book.title}</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
      <li>
        <button type="button" class="row" onclick={() => onGo('cover')}>
          <span class="row-text">
            <strong>Tipo de tapa</strong>
            <small>{covers.find((option) => option.id === book.binding_type)?.title}</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
      {#if book.chapters.length > 1}
        <li>
          <button type="button" class="row" onclick={() => onGo('chapters')}>
            <span class="row-text">
              <strong>Orden de las partes</strong>
              <small>{book.chapters.map((chapter) => chapter.title).join(', ')}</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
      {/if}
    </ul>
  {/if}
  <p class="visually-hidden" role="status">{busy ? 'Haciendo el libro…' : ''}</p>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
</div>

<style>
  .book {
    align-self: center;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 0.6rem;
    inline-size: min(11rem, 100%);
    aspect-ratio: 170 / 240;
    padding: 1.2rem;
    border-radius: 4px 12px 12px 4px;
    border-inline-start: 0.7rem solid #7c1531;
    background: var(--color-berry-ink);
    color: #fff;
    text-align: center;
    box-shadow: 0 10px 24px rgba(30, 25, 22, 0.25);
  }

  .book strong {
    font-family: var(--font-display);
    font-size: 1.2rem;
    line-height: 1.2;
  }

  .book span {
    font-size: 0.85rem;
  }

  /* La separación y el borde claro los pone la regla de `.rows` en bento.css. */
  .chapter:focus-visible {
    outline: 3px solid var(--focus-ring);
  }

  .center {
    text-align: center;
  }

  /* Si el nombre de la parte no cabe junto al botón, el botón pasa debajo. */
  .chapter {
    flex-wrap: wrap;
  }

  .chapter .row-text {
    min-inline-size: min-content;
  }

  .notice {
    padding: 0.8rem 1rem;
    border-radius: var(--radius-sm);
    background: var(--color-saffron-soft);
  }
</style>
