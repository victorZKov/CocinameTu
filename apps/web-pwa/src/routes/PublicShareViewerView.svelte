<script lang="ts">
  import { tick } from 'svelte';
  import {
    ActiveCookingView,
    CategoryIllustration,
    Icon,
    ImportBundleModal,
    PeopleStepper,
    userMessage,
    type RecipeCardItem,
    type ScaledRecipe,
  } from '@recetario/ui-shared';
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';
  import type { SharedPackCards, WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    shareId: string;
    fragmentHash: string;
    onGo: (path: string) => void;
  }

  let { backend, shareId, fragmentHash, onGo }: Props = $props();

  let loading = $state(true);
  let announcement = $state('');
  let retrying = $state(false);
  let recipeTitle: HTMLElement | undefined = $state();
  let errorMessage = $state<string | null>(null);
  let scaleError = $state<string | null>(null);
  let pack = $state.raw<SharedPackCards | null>(null);
  let selected = $state(0);
  let scaled = $state.raw<ScaledRecipe | null>(null);
  let cooking = $state(false);
  let saving = $state(false);
  let savedSomething = false;
  let cookButton = $state<HTMLButtonElement>();

  let card = $derived<RecipeCardItem | null>(pack?.recipes[selected] ?? null);
  let lines = $derived(
    scaled?.ingredients.map((entry) => entry.item.display_text) ??
      card?.doc.ingredients.map((entry) => entry.display_text) ??
      [],
  );
  let steps = $derived(scaled?.steps ?? card?.doc.steps ?? []);
  let cookingDoc = $derived(card ? { ...card.doc, steps } : null);
  let pageLink = $derived(`${window.location.origin}/s/${shareId}${fragmentHash}`);

  let scaleSeq = 0;

  async function scaleTo(people: number): Promise<void> {
    const doc = card?.doc;
    if (!doc) return;
    const request = ++scaleSeq;
    scaleError = null;
    try {
      const next = await backend.scaleRecipe(doc, people);
      if (request !== scaleSeq || card?.doc.id !== doc.id) return;
      scaled = next;
    } catch (err) {
      if (request !== scaleSeq || card?.doc.id !== doc.id) return;
      scaleError = userMessage(err, 'No se han podido ajustar las cantidades.');
    }
  }

  function choose(index: number): void {
    scaleSeq += 1;
    scaleError = null;
    selected = index;
    scaled = null;
    const doc = pack?.recipes[index]?.doc;
    if (doc) void scaleTo(doc.servings_base);
  }

  // Al reintentar se deja el aviso de fallo en pantalla, para que el botón no pierda el foco.
  async function load(retry = false): Promise<void> {
    if (retry) {
      retrying = true;
    } else {
      retrying = false;
      loading = true;
      errorMessage = null;
    }
    pack = null;
    announcement = 'Abriendo la receta…';
    try {
      const key = fragmentHash.replace(/^#/, '').trim();
      if (!key) {
        throw new Error('A este enlace le falta una parte. Pide que te lo envíen otra vez.');
      }
      pack = await backend.decryptPublicShareRoute(shareId, key);
      choose(0);
      announcement = `Receta abierta: ${pack.recipes[0]?.doc.title ?? ''}`;
      errorMessage = null;
    } catch (err) {
      // La primera vez ya lo dice el aviso; al reintentar su texto puede no cambiar.
      announcement = retry ? 'No se ha podido abrir la receta' : '';
      errorMessage = userMessage(err, 'No se ha podido abrir. Pide que te lo envíen otra vez.');
    } finally {
      loading = false;
      retrying = false;
    }
    if (!retry || errorMessage) return;
    await tick();
    // Solo si el foco se ha quedado sin sitio al quitar el botón.
    if (document.activeElement === document.body) recipeTitle?.focus();
  }

  function retryLoad(): void {
    if (!retrying) void load(true);
  }

  $effect(() => {
    void shareId;
    void fragmentHash;
    void load();
  });

  // Cocinar es una entrada del historial: el botón «atrás» del móvil vuelve a la receta.
  $effect(() => {
    const onPop = (): void => {
      if (!cooking) return;
      cooking = false;
      void tick().then(() => cookButton?.focus());
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  });

  function cook(): void {
    history.pushState({}, '');
    cooking = true;
    window.scrollTo(0, 0);
  }

  async function closeSaving(): Promise<void> {
    saving = false;
    if (!savedSomething) return;
    // WebKit no deja poner el foco en la página nueva si la vista se quita con la ventana abierta.
    await tick();
    onGo('/app');
  }
</script>

{#if cooking && cookingDoc}
  <main class="app-main cook-main">
    <ActiveCookingView
      recipe={cookingDoc}
      ingredients={lines}
      onSetWakeLock={(enabled) => backend.setCookingWakeLock(enabled)}
      onExit={() => history.back()}
    />
  </main>
{:else}
  <div class="received">
    <SiteHeader {onGo} />
    <main class="page">
      <p class="visually-hidden" role="status">{announcement}</p>
      {#if loading}
        <h1>Abriendo la receta…</h1>
      {:else if errorMessage}
        <h1>No se ha podido abrir la receta</h1>
        <p role="alert">{errorMessage}</p>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          aria-disabled={retrying}
          onclick={retryLoad}
        >
          {retrying ? 'Abriendo…' : 'Probar otra vez'}
        </button>
      {:else if pack && card}
        <p class="from">
          {#if pack.shared_by}
            {pack.shared_by} te ha enviado {pack.recipes.length > 1 ? 'estas recetas' : 'esta receta'}
          {:else}
            Te han enviado {pack.recipes.length > 1 ? 'estas recetas' : 'esta receta'}
          {/if}
        </p>

        {#if pack.recipes.length > 1}
          <ul class="rows">
            {#each pack.recipes as entry, index (entry.doc.id)}
              <li>
                <button
                  type="button"
                  class="row"
                  aria-pressed={index === selected}
                  onclick={() => choose(index)}
                >
                  <CategoryIllustration category={entry.doc.category} size={44} />
                  <span class="row-text"><strong>{entry.doc.title}</strong></span>
                  {#if index === selected}
                    <span class="row-icon"><Icon name="check" /></span>
                  {/if}
                </button>
              </li>
            {/each}
          </ul>
        {/if}

        <div class="picture">
          {#if card.cover_data_url}
            <img src={card.cover_data_url} alt="" />
          {:else}
            <CategoryIllustration category={card.doc.category} size={110} />
          {/if}
        </div>
        <div>
          <h1 tabindex="-1" bind:this={recipeTitle}>{card.doc.title}</h1>
          {#if card.total_minutes > 0}
            <p class="lead">Se hace en {card.total_minutes} minutos</p>
          {/if}
        </div>

        <button
          bind:this={cookButton}
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          onclick={cook}
        >
          Cocinar paso a paso
        </button>
        <button
          type="button"
          class="btn-pill btn-neutral main-action"
          onclick={() => (saving = true)}
        >
          {pack.recipes.length > 1 ? 'Guardar las recetas' : 'Guardar la receta'}
        </button>

        {#if card.doc.author_note}<p class="tip">{card.doc.author_note}</p>{/if}

        <h2>Ingredientes</h2>
        <PeopleStepper
          value={scaled?.target_servings ?? card.doc.servings_base}
          onChange={(next) => void scaleTo(next)}
        />
        {#if scaleError}
          <p class="error-text" role="alert">{scaleError}</p>
        {/if}
        <ul class="lines">
          {#each lines as line, i (i)}<li>{line}</li>{/each}
        </ul>

        <h2>Cómo se hace</h2>
        <ol class="lines steps">
          {#each steps as step (step.step_number)}<li>{step.instruction}</li>{/each}
        </ol>

        <section class="invite">
          <h2>Guarda también tus recetas</h2>
          <p>Con CocinameTu las tienes siempre a mano en el móvil. Es gratis.</p>
          <button type="button" class="btn-pill btn-neutral main-action" onclick={() => onGo('/')}>
            Conocer la aplicación
          </button>
        </section>
      {/if}
    </main>
    <SiteFooter {onGo} />
  </div>

  <ImportBundleModal
    {backend}
    open={saving}
    initialText={pageLink}
    onClose={() => void closeSaving()}
    onImported={(result) => {
      if (result.saved.length > 0) savedSomething = true;
    }}
  />
{/if}

<style>
  .received {
    max-inline-size: 700px;
    margin-inline: auto;
    padding-inline: 1.1rem;
    padding-block-end: 3rem;
  }

  .cook-main {
    padding-block-end: 1rem;
  }

  /* Con la letra muy grande el nombre pasa debajo del dibujo para no partirse letra a letra. */
  .rows .row {
    flex-wrap: wrap;
  }

  .rows .row-text {
    flex: 1 1 6em;
  }

  .main-action {
    padding-inline: clamp(8px, 100vw - 15rem, min(1.25rem, 28px));
    overflow-wrap: anywhere;
  }

  .from {
    font-weight: 700;
    color: var(--color-mint-ink);
  }

  .picture {
    display: grid;
    place-items: center;
    block-size: 12rem;
    overflow: hidden;
    border-radius: var(--radius-bento);
    background: #ffe3d3;
  }

  .picture img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .tip,
  .invite {
    padding: 1rem 1.2rem;
    border-radius: var(--radius-md);
  }

  .tip {
    background: var(--color-saffron-soft);
  }

  .invite {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
    background: var(--color-tangerine-soft);
  }

  .lines {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 1.1rem;
  }

  .lines li {
    padding-block: 0.7rem;
    border-block-end: 1px solid var(--border-subtle);
  }

  .steps {
    padding-inline-start: 1.5rem;
    list-style: decimal;
  }
</style>
