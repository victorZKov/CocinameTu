<script lang="ts">
  import { tick } from 'svelte';
  import {
    addPart,
    chosenChapters,
    includedIn,
    isOthers,
    movePartUp,
    putInPart,
    rememberedSelection,
    rememberSelection,
    removePart,
    renamePart,
    setIncluded,
    takeOutOfPart,
    updateSelection,
    type BookSelection,
  } from '../bookParts.js';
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

  const NEW_PART = 'Apartado nuevo';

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

  function spec() {
    const { title, subtitle, dedication, binding_type, trim_size, paper_ppi, template_style } = book;
    return { title, subtitle, dedication, binding_type, trim_size, paper_ppi, template_style };
  }

  /** Recetas con las que se ha preparado el libro. Pueden llegar o irse con los buzones. */
  let prepared = '';
  $effect(() => {
    const ids = recipes
      .map((item) => item.doc.id)
      .sort()
      .join(' ');
    if (!ids || ids === prepared) return;
    prepared = ids;
    void refresh();
  });

  async function refresh(): Promise<void> {
    error = '';
    try {
      const next = await backend.previewBookStudio(spec());
      // Mientras contestaba se puede haber escrito el título.
      book = { ...next, ...spec() };
      change(updateSelection(selection, book.chapters));
    } catch (err) {
      error = userMessage(err, 'No se ha podido preparar el libro.');
    }
  }

  /** Qué recetas van y en qué apartado. */
  let selection = $state.raw<BookSelection>(rememberedSelection());
  let chosen = $derived(chosenChapters(selection));
  let count = $derived(chosen.reduce((sum, chapter) => sum + chapter.recipe_ids.length, 0));
  let total = $derived(selection.parts.reduce((sum, part) => sum + part.recipe_ids.length, 0));
  let titles = $derived(new Map(recipes.map((item) => [item.doc.id, item.doc.title])));
  /** Todas las recetas, en el orden de los apartados, con el nombre del suyo. */
  let placed = $derived(
    selection.parts.flatMap((part) => part.recipe_ids.map((id) => ({ id, part }))),
  );

  let openPartId = $state<string | null>(null);
  let openPart = $derived(selection.parts.find((part) => part.id === openPartId));
  let partName = $state('');
  /** Las recetas que se pueden marcar en un apartado. No se reordenan al marcarlas. */
  let choices = $derived(
    recipes.map((item) => item.doc.id).filter((id) => !selection.left_out.includes(id)),
  );

  function change(next: BookSelection): void {
    selection = next;
    rememberSelection(next);
  }

  function howMany(recipeCount: number): string {
    return recipeCount === 1 ? '1 receta' : `${recipeCount} recetas`;
  }

  function showPart(id: string, name: string): void {
    openPartId = id;
    partName = name;
    onGo('part');
  }

  function newPart(): void {
    let n = 1;
    while (selection.parts.some((part) => part.id === `propio:${n}`)) n += 1;
    change(addPart(selection, `propio:${n}`, NEW_PART));
    showPart(`propio:${n}`, '');
  }

  function dropPart(id: string): void {
    change(removePart(selection, id));
    onBack();
  }

  /** Posición nueva del último apartado movido, para quien no ve la lista. */
  let movedNotice = $state('');
  let partList = $state<HTMLOListElement>();
  $effect(() => {
    void panel;
    movedNotice = '';
  });

  async function moveUp(position: number): Promise<void> {
    const moved = selection.parts[position];
    if (!moved) return;
    change(movePartUp(selection, position));
    movedNotice = `${moved.title}, ahora en la posición ${position}`;
    // Al reordenar se pierde el foco. El primero no tiene botón de subir: el foco va a su fila.
    await tick();
    const row = partList?.children[position - 1];
    (row?.querySelector<HTMLElement>('.up') ?? row?.querySelector<HTMLElement>('button'))?.focus();
  }

  async function make(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    savedPath = null;
    try {
      files = await backend.compileBookPdfs(spec(), chosen);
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
  {:else if panel === 'recipes'}
    <BackHeader {onBack} />
    <h1>¿Qué recetas van en el libro?</h1>
    <p class="lead" role="status">
      {count === total ? `Van todas: ${howMany(total)}.` : `Van ${count} de ${howMany(total)}.`}
    </p>
    <button
      type="button"
      class="btn-pill btn-neutral main-action"
      onclick={() =>
        change(
          setIncluded(
            selection,
            placed.map((item) => item.id),
            count < total,
          ),
        )}
    >
      {count < total ? 'Ponerlas todas' : 'Quitarlas todas'}
    </button>
    <ul class="rows">
      {#each placed as item (item.id)}
        <li>
          <label class="row">
            <input
              type="checkbox"
              checked={!selection.left_out.includes(item.id)}
              onchange={(e) => change(setIncluded(selection, [item.id], e.currentTarget.checked))}
            />
            <span class="row-text">
              <strong>{titles.get(item.id)}</strong><small>{item.part.title}</small>
            </span>
          </label>
        </li>
      {/each}
    </ul>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
      Listo
    </button>
  {:else if panel === 'part' && openPart}
    {const part = $derived(openPart)}
    <BackHeader {onBack} />
    <h1>{part.title}</h1>
    <div class="field">
      <label for="b-part">Nombre del apartado</label>
      <input
        id="b-part"
        type="text"
        maxlength="60"
        aria-describedby="b-part-help"
        bind:value={partName}
        oninput={() => change(renamePart(selection, part.id, partName))}
      />
      <p id="b-part-help" class="lead">Por ejemplo: «De la abuela» o «Para Navidad».</p>
    </div>
    <h2 id="b-part-recipes">Recetas de este apartado</h2>
    {#if isOthers(part)}
      <p class="lead">Para mover una receta, abre otro apartado y márcala allí.</p>
      <ul class="rows" aria-labelledby="b-part-recipes">
        {#each includedIn(selection, part) as id (id)}
          <li class="row"><strong>{titles.get(id)}</strong></li>
        {/each}
      </ul>
    {:else}
      <p class="lead">Marca las que quieras. Si quitas una, pasa a «Otras recetas».</p>
      <ul class="rows" aria-labelledby="b-part-recipes">
        {#each choices as id (id)}
          {const now = $derived(selection.parts.find((other) => other.recipe_ids.includes(id)))}
          <li>
            <label class="row">
              <input
                type="checkbox"
                checked={now?.id === part.id}
                onchange={(e) =>
                  change(
                    e.currentTarget.checked
                      ? putInPart(selection, id, part.id)
                      : takeOutOfPart(selection, id),
                  )}
              />
              <span class="row-text">
                <strong>{titles.get(id)}</strong>
                {#if now && now.id !== part.id}<small>Ahora está en «{now.title}»</small>{/if}
              </span>
            </label>
          </li>
        {/each}
      </ul>
    {/if}
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
      Listo
    </button>
    {#if !isOthers(part) || part.recipe_ids.length === 0}
      <button
        type="button"
        class="btn-pill btn-neutral main-action"
        onclick={() => dropPart(part.id)}
      >
        Quitar este apartado
      </button>
    {/if}
  {:else if panel === 'chapters' || panel === 'part'}
    <BackHeader {onBack} />
    <h1>Apartados del libro</h1>
    <p class="lead">Pulsa un apartado para cambiarle el nombre o elegir sus recetas.</p>
    <ol class="rows" bind:this={partList}>
      {#each selection.parts as part, i (part.id)}
        {const inside = $derived(includedIn(selection, part).length)}
        <li class="part">
          <button type="button" class="row" onclick={() => showPart(part.id, part.title)}>
            <span class="row-text">
              <strong>{i + 1}. {part.title}</strong>
              <small>{inside === 0 ? 'Sin recetas: no sale en el libro' : howMany(inside)}</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
          {#if i > 0}
            <button
              type="button"
              class="btn-pill btn-neutral up"
              aria-label="Poner antes «{part.title}»"
              onclick={() => void moveUp(i)}
            >
              Poner antes
            </button>
          {/if}
        </li>
      {/each}
    </ol>
    <p class="visually-hidden" role="status">{movedNotice}</p>
    <button type="button" class="btn-pill btn-neutral main-action" onclick={newPart}>
      Añadir un apartado
    </button>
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
      {#if count === 0 && total > 0}
        Elige al menos una receta para hacer el libro.
      {:else if count < total}
        Con {count} de tus {total} recetas, para llevarlo a una imprenta.
      {:else}
        Con {count === 1 ? 'tu receta' : `tus ${count} recetas`}, para llevarlo a una imprenta.
      {/if}
    </p>
    {#each book.dpi_warnings.filter((w) => !selection.left_out.includes(w.recipe_id)) as warning (warning.recipe_id)}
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
        <button type="button" class="row" onclick={() => onGo('recipes')}>
          <span class="row-text">
            <strong>Recetas del libro</strong>
            <small>{count === total ? 'Todas' : `${count} de ${total}`}</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
      <li>
        <button type="button" class="row" onclick={() => onGo('chapters')}>
          <span class="row-text">
            <strong>Apartados</strong>
            <small>{chosen.map((chapter) => chapter.title).join(', ')}</small>
          </span>
          <span class="row-arrow"><Icon name="arrow" size={22} /></span>
        </button>
      </li>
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

  .center {
    text-align: center;
  }

  /* Si el nombre del apartado no cabe junto al botón, el botón pasa debajo. */
  .part {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
  }

  .part .row {
    flex: 1 1 12rem;
    inline-size: auto;
    min-inline-size: min-content;
  }

  .up {
    margin: 0.5rem min(1rem, 22px);
  }

  label.row {
    cursor: pointer;
  }

  label.row input {
    flex: none;
    inline-size: min(1.6rem, 40px);
    block-size: min(1.6rem, 40px);
    accent-color: var(--color-action);
  }

  .notice {
    padding: 0.8rem 1rem;
    border-radius: var(--radius-sm);
    background: var(--color-saffron-soft);
  }
</style>
