<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { Snippet } from 'svelte';
  import BackHeader from './components/BackHeader.svelte';
  import BottomNav from './components/BottomNav.svelte';
  import ImportBundleModal from './components/ImportBundleModal.svelte';
  import Notices from './components/Notices.svelte';
  import ShareSheetBento from './components/ShareSheetBento.svelte';
  import { photoToJpeg } from './photo.js';
  import { createScreenFocus, focusContent } from './screenFocus.js';
  import { screenTitle } from './screenTitle.js';
  import { createSpaceSync, type SpaceSyncState } from './spaceSync.js';
  import { spaceNames } from './spaceWords.js';
  import { applyLargeText, readLargeText } from './textSize.js';
  import type {
    AddWay,
    AppTab,
    AppView,
    Dictation,
    ImportPreview,
    ImportResult,
    NutritionPerServingView,
    RecetarioBackend,
    RecipeCardItem,
    RecipeSpaceMark,
    ScaledRecipe,
    SetupState,
    SpaceNotice,
    SpaceView,
    SubstitutionGoal,
    VariantSuggestionItem,
  } from './types.js';
  import { userMessage } from './userMessage.js';
  import ActiveCookingView from './views/ActiveCookingView.svelte';
  import AddRecipeView from './views/AddRecipeView.svelte';
  import BookView from './views/BookView.svelte';
  import EditRecipeView from './views/EditRecipeView.svelte';
  import HomeView from './views/HomeView.svelte';
  import JoinSpaceView from './views/JoinSpaceView.svelte';
  import LockView from './views/LockView.svelte';
  import NoticesView from './views/NoticesView.svelte';
  import PutInSpaceView from './views/PutInSpaceView.svelte';
  import RecipeDetailView from './views/RecipeDetailView.svelte';
  import RecipesView from './views/RecipesView.svelte';
  import SettingsView from './views/SettingsView.svelte';
  import SpaceAddRecipesView from './views/SpaceAddRecipesView.svelte';
  import SpaceDetailView from './views/SpaceDetailView.svelte';
  import SpaceInviteView from './views/SpaceInviteView.svelte';
  import SpacePeopleView from './views/SpacePeopleView.svelte';
  import SpacesView from './views/SpacesView.svelte';
  import WelcomeView from './views/WelcomeView.svelte';

  interface Props {
    backend: RecetarioBackend;
    /** Ajustes propios de la web. */
    extraSettings?: Snippet;
  }

  let { backend, extraSettings }: Props = $props();

  let view = $state.raw<AppView>({ name: 'home' });
  let recipes = $state.raw<RecipeCardItem[]>([]);
  let setup = $state.raw<SetupState | null>(null);
  let ready = $state(false);
  /** No se han podido leer las recetas al abrir: se explica en la pantalla hasta que se consiga. */
  let openFailed = $state(false);
  let toast = $state<string | null>(null);
  let errorNotice = $state<string | null>(null);

  let scaled = $state.raw<ScaledRecipe | null>(null);
  let nutrition = $state.raw<NutritionPerServingView | null>(null);
  let goal = $state<SubstitutionGoal | null>(null);
  let answeredGoal = $state<SubstitutionGoal | null>(null);
  let suggestions = $state.raw<VariantSuggestionItem[]>([]);
  let savingVariant = $state(false);
  let sending = $state(false);
  let receiving = $state(false);
  let mailboxRefreshTick = $state(0);
  let pendingSyncPreviews = $state.raw<ImportPreview[]>([]);
  let activeSyncPreview = $derived(pendingSyncPreviews[0] ?? null);
  let importOpen = $derived(receiving || activeSyncPreview !== null);

  // --- Buzones compartidos. Sin `listSpaces` no aparece nada de esto. ---
  let spaces = $state.raw<SpaceView[]>([]);
  let notices = $state.raw<SpaceNotice[]>([]);
  let syncState = $state<SpaceSyncState>('ok');
  /** Hay un cambio de buzones en marcha: no se empieza otro. */
  let spaceBusy = $state(false);
  let hasSpaces = $derived(Boolean(backend.listSpaces));
  let activeSpaces = $derived(spaces.filter((space) => space.status === 'active'));
  let unseen = $derived(notices.filter((notice) => !notice.seen).length);
  let openSpace = $derived.by(() => {
    const id = view.name === 'space' ? view.space : null;
    return spaces.find((space) => space.space_id === id) ?? null;
  });
  /** Invitación que aún no se puede enseñar. */
  let pendingInvite = $state<string | null>(null);
  /** Se está borrando la receta abierta: que ya no esté no hay que explicarlo. */
  let removing = $state(false);

  let voice = $state.raw<Dictation | null>(null);
  $effect(() => {
    // Sin transcripción en el propio móvil no se ofrece dictar.
    const dictation = backend.dictation;
    void dictation
      ?.status()
      .then((state) => (voice = state === 'unsupported' ? null : dictation))
      .catch(() => undefined);
  });

  let ways = $derived<AddWay[]>([
    ...(voice ? (['speak'] as const) : []),
    ...(backend.recognizePhoto ? (['photo'] as const) : []),
    'write',
    ...(backend.canImportLinks ? (['web'] as const) : []),
    'paste',
  ]);
  let current = $derived(
    'id' in view ? (recipes.find((item) => item.doc.id === (view as { id: string }).id) ?? null) : null,
  );
  let cookingDoc = $derived(
    current ? { ...current.doc, steps: scaled?.steps ?? current.doc.steps } : null,
  );
  let tab = $derived<AppTab | null>(
    openFailed
      ? null
      : view.name === 'home' || view.name === 'recipes'
      ? view.name
      : (view.name === 'book' || view.name === 'settings') && !view.panel
        ? view.name
        : null,
  );

  // Con la aplicación cerrada el título no dice qué receta había abierta.
  $effect(() => {
    if (setup?.locked) document.title = 'CocinameTu';
    else if (openFailed) document.title = 'No se abren tus recetas · CocinameTu';
    else document.title = screenTitle(view, current?.doc.title, openSpace?.name);
  });

  // --- Moverse por la app. Cada pantalla es una entrada del historial. ---

  /** `true` mientras se añade o corrige: al terminar, «atrás» no vuelve a un formulario ya guardado. */
  let formOpen = false;

  /** Número de la entrada del historial en la que se está. Cada entrada guarda el suyo en `n`. */
  let entry: number = (history.state as { n?: number } | null)?.n ?? 0;

  function isForm(target: AppView): boolean {
    return target.name === 'add' || target.name === 'edit';
  }

  const screenFocus = createScreenFocus();
  let screenEl: HTMLDivElement;
  $effect(() => screenFocus.watch(screenEl));

  function show(next: AppView): void {
    screenFocus.screenChanges();
    // Al salir de cocinar, el foco vuelve al botón con el que se empezó.
    if (view.name === 'cook' && next.name === 'recipe') {
      void tick().then(() =>
        document.querySelector<HTMLElement>('[data-cook]')?.focus({ preventScroll: true }),
      );
    }
    if (view.name === 'cook' && next.name !== 'cook' && recipesWaiting) void refreshAfterSync();
    if (syncsOnOpen(next)) requestSync();
    removing = false;
    const changed = !('id' in next) || !('id' in view) || next.id !== view.id;
    view = next;
    if ('id' in next && changed) {
      void loadRecipe(next.id);
    } else if (!('id' in next)) {
      recipeLoadSeq += 1;
      servingsScaleSeq += 1;
    }
    if (next.name !== 'cook' && next.name !== 'add') window.scrollTo(0, 0);
  }

  function go(next: AppView): void {
    if (isForm(next)) formOpen = true;
    entry += 1;
    history.pushState({ view: next, n: entry }, '');
    show(next);
  }

  function back(): void {
    history.back();
  }

  /** Cambia la pantalla actual por otra: «atrás» no vuelve a la que había. */
  function replace(next: AppView): void {
    history.replaceState({ view: next, n: entry }, '');
    show(next);
  }

  function finishForm(id: string): void {
    formOpen = false;
    const next: AppView = { name: 'recipe', id };
    history.replaceState({ view: next, n: entry }, '');
    screenFocus.screenChanges();
    view = next;
    void loadRecipe(id);
    window.scrollTo(0, 0);
  }

  $effect(() => {
    applyLargeText(readLargeText());
    history.replaceState({ view, n: entry }, '');
    const onPop = (event: PopStateEvent): void => {
      const state = event.state as { view?: AppView; n?: number } | null;
      // Una entrada sin número no es de esta parte de la app: se toma como la anterior.
      const n = state?.n ?? entry - 1;
      if (setup?.locked) {
        // Cerrada, «atrás» no cambia de pantalla: se vuelve a la entrada en la que se estaba. No se
        // añade ninguna, así el historial queda igual al abrir.
        if (n !== entry) history.go(entry - n);
        return;
      }
      entry = n;
      const target = state?.view ?? { name: 'home' };
      if (target.name === 'welcome' && setup?.done) {
        // El asistente ya ha terminado: sus pantallas no vuelven a salir.
        history.replaceState({ view: { name: 'home' } satisfies AppView, n: entry }, '');
        show({ name: 'home' });
        afterWelcome?.();
        afterWelcome = null;
        return;
      }
      if (isForm(target) && !formOpen) {
        history.back();
        return;
      }
      if (!isForm(target)) formOpen = false;
      if ('id' in target && !recipes.some((item) => item.doc.id === target.id)) {
        history.back();
        return;
      }
      if (target.name === 'space' && !spaces.some((space) => space.space_id === target.space)) {
        history.back();
        return;
      }
      show(target);
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  });

  // --- Datos ---

  let listSeq = 0;
  let listShown = 0;

  /** Una lista pedida antes que la que ya se ve no la sustituye. */
  function showRecipes(req: number, next: RecipeCardItem[]): void {
    if (req <= listShown) return;
    listShown = req;
    recipes = next;
  }

  async function refresh(): Promise<void> {
    const req = ++listSeq;
    showRecipes(req, await backend.listRecipes());
    ready = true;
  }

  function showUpdated(updated: RecipeCardItem): void {
    showRecipes(
      ++listSeq,
      recipes.map((item) => (item.doc.id === updated.doc.id ? { ...item, ...updated } : item)),
    );
  }

  // --- Buzones y avisos ---

  let spacesSeq = 0;
  let spacesShown = 0;

  async function refreshSpaces(): Promise<void> {
    if (!backend.listSpaces) return;
    const req = ++spacesSeq;
    const [nextSpaces, nextNotices] = await Promise.all([
      backend.listSpaces(),
      backend.listNotices?.() ?? [],
    ]);
    if (req <= spacesShown) return;
    spacesShown = req;
    spaces = nextSpaces;
    notices = nextNotices;
  }

  /** Han llegado recetas mientras se cocinaba: se leen al terminar, para no cambiar los pasos. */
  let recipesWaiting = false;

  async function refreshAfterSync(): Promise<void> {
    await refreshSpaces();
    const req = ++listSeq;
    const next = await backend.listRecipes();
    recipesWaiting = view.name === 'cook';
    if (recipesWaiting) return;
    const before = JSON.stringify(current?.doc);
    showRecipes(req, next);
    if (current && JSON.stringify(current.doc) !== before) void loadRecipe(current.doc.id);
  }

  const syncSpaces = createSpaceSync(
    async () => (await backend.syncSpaces?.()) ?? { offline: false },
    async (state) => {
      syncState = state;
      await refreshAfterSync();
    },
  );

  function requestSync(afterChange = false): void {
    if (!hasSpaces || !backend.syncSpaces || !ready || openFailed || setup?.locked) return;
    syncSpaces(afterChange);
  }

  function syncsOnOpen(next: AppView): boolean {
    return (
      next.name === 'recipes' ||
      next.name === 'notices' ||
      ((next.name === 'spaces' || next.name === 'space') && !next.panel)
    );
  }

  // Quien espera a que le acepten, o a que alguien pida entrar, no tiene que salir de la pantalla.
  const SYNC_EVERY_MS = 20_000;
  let showsNews = $derived(
    spaces.length > 0 &&
      (view.name === 'home' ||
        view.name === 'notices' ||
        view.name === 'spaces' ||
        view.name === 'space'),
  );
  $effect(() => {
    if (!showsNews) return;
    const timer = setInterval(() => {
      if (!document.hidden) requestSync();
    }, SYNC_EVERY_MS);
    return () => clearInterval(timer);
  });

  /** Lee lo guardado en el móvil y después pide lo nuevo. */
  async function startSpaces(): Promise<void> {
    await refreshSpaces().catch(() => undefined);
    requestSync();
  }

  /** Hace un cambio en un buzón y pone la pantalla al día. */
  async function runSpaceChange(
    fallback: string,
    action: () => Promise<unknown>,
    done?: string,
  ): Promise<boolean> {
    if (spaceBusy) return false;
    spaceBusy = true;
    let ok = true;
    try {
      await action();
    } catch (err) {
      ok = false;
      notifyError(userMessage(err, fallback));
    }
    // Aunque falle puede haber cambiado algo. Si no se puede leer, lo hará la próxima vez.
    await Promise.all([refreshSpaces(), refresh()]).catch(() => undefined);
    spaceBusy = false;
    if (ok && done) notify(done);
    requestSync(true);
    void focusTitleIfLost();
    return ok;
  }

  async function noticesSeen(): Promise<void> {
    try {
      await backend.markNoticesSeen?.();
      await refreshSpaces();
    } catch {
      // Seguirán como no vistos.
    }
  }

  function openNotice(notice: SpaceNotice): void {
    const { recipe_id: recipe, space_id: space } = notice;
    const inside = activeSpaces.some((item) => item.space_id === space);
    if (notice.kind !== 'new_recipes' || !inside) go({ name: 'space', space });
    else if (notice.count === 1 && recipe && recipes.some((item) => item.doc.id === recipe)) {
      go({ name: 'recipe', id: recipe });
    } else go({ name: 'recipes', filter: space });
  }

  async function putInSpace(space: SpaceView): Promise<void> {
    const item = current;
    if (!item) return;
    const ok = await runSpaceChange(
      'No se ha podido poner en el buzón.',
      async () => backend.putRecipeInSpace?.(item.doc.id, space.space_id),
      `${item.doc.title} ya está en ${space.name}`,
    );
    if (ok && view.name === 'put') back();
  }

  /** Con un solo buzón no hay nada que preguntar. */
  function choosePlace(): void {
    const item = current;
    const only = activeSpaces.length === 1 ? activeSpaces[0] : undefined;
    if (!item) return;
    if (only) void putInSpace(only);
    else go({ name: 'put', id: item.doc.id });
  }

  function retire(mark: RecipeSpaceMark): void {
    const item = current;
    if (!item) return;
    void runSpaceChange(
      'No se ha podido quitar del buzón.',
      async () => {
        await backend.retireRecipeFromSpace?.(item.doc.id, mark.space_id);
        // Una receta de otra persona desaparece al quitarla: no hay que explicar que ya no está.
        removing = item.read_only ?? false;
      },
      `Quitada de ${mark.name}`,
    ).then((ok) => {
      if (ok && !current && view.name === 'recipe') back();
      else removing = false;
    });
  }

  async function saveCopy(): Promise<void> {
    const item = current;
    if (!item) return;
    let copy: string | undefined;
    const ok = await runSpaceChange(
      'No se ha podido guardar en tus recetas.',
      async () => {
        copy = await backend.saveSpaceRecipeCopy?.(item.doc.id);
      },
      'Guardada en tus recetas. Esta copia es tuya y puedes cambiarla.',
    );
    if (ok && copy && recipes.some((entry) => entry.doc.id === copy)) go({ name: 'recipe', id: copy });
  }

  /**
   * Enseña una invitación a un buzón. `link` puede ser el enlace o el mensaje entero. Si la
   * aplicación está cerrada con la huella, empezando o con algo a medias, espera a que se pueda.
   */
  export function openInvite(link: string): void {
    if (!backend.previewSpaceInvite) return;
    pendingInvite = link;
    if (ready && !setup?.locked && (isForm(view) || view.name === 'cook')) {
      notify('Ha llegado una invitación a un buzón. Se abrirá cuando termines aquí.');
    }
  }

  $effect(() => {
    const link = pendingInvite;
    if (!link || !ready || !setup?.done || setup.locked || openFailed || importOpen) return;
    if (isForm(view) || view.name === 'cook' || view.name === 'welcome') return;
    untrack(() => {
      pendingInvite = null;
      sending = false;
      go({ name: 'join', link });
    });
  });

  function cannotOpen(): void {
    openFailed = true;
  }

  function retryOpen(): void {
    openFailed = false;
    ready = false;
    start().catch(cannotOpen);
  }

  /** Una ventana que se ha abierto sola no tiene a qué devolver el foco al cerrarse. */
  async function focusTitleIfLost(): Promise<void> {
    await tick();
    // El foco puede seguir un instante en la ventana recién cerrada: también cuenta como perdido.
    const active = document.activeElement;
    const lost = !active || active === document.body || active.closest('dialog:not([open])') !== null;
    if (setup?.locked || !lost) return;
    const title = screenEl.querySelector<HTMLElement>('main h1');
    if (title) focusContent(title);
  }

  function enqueueSyncConflicts(previews: ImportPreview[]): void {
    // Cada sincronización devuelve todo lo que sigue sin decidir, también lo que ya está en la cola.
    const queued = new Set(pendingSyncPreviews.flatMap((p) => p.recipes.map((r) => r.sync_id)));
    const added = previews
      .map((p) => ({ ...p, recipes: p.recipes.filter((r) => !r.sync_id || !queued.has(r.sync_id)) }))
      .filter((p) => p.recipes.length > 0);
    if (added.length > 0) pendingSyncPreviews = [...pendingSyncPreviews, ...added];
  }

  async function pullSyncAtStartup(): Promise<void> {
    if (!backend.pullLinkedBrowsersSync) return;
    try {
      const res = await backend.pullLinkedBrowsersSync();
      if (res.saved_new > 0) {
        await refresh();
        if (res.saved_new > 0) {
          notify(
            res.saved_new === 1
              ? 'Ha llegado 1 receta nueva desde tu ordenador'
              : `Han llegado ${res.saved_new} recetas nuevas desde tu ordenador`,
          );
        }
      }
      if (res.import_previews.length > 0) {
        enqueueSyncConflicts(res.import_previews);
      }
    } catch {
      // Sin conexión al arrancar: la descarga se reintenta al abrir Ordenadores conectados; lo que
      // ya estaba guardado sin decidir se enseña ahora.
      enqueueSyncConflicts((await backend.pendingSyncConflicts?.().catch(() => [])) ?? []);
    }
  }

  async function start(): Promise<void> {
    const state = await backend.setup();
    if (!state.done) {
      view = { name: 'welcome', step: 0 };
      history.replaceState({ view, n: entry }, '');
    }
    setup = state;
    if (!state.locked) {
      await refresh();
      void pullSyncAtStartup();
      void startSpaces();
    }
  }

  $effect(() => {
    start().catch(cannotOpen);
  });

  async function reloadSetup(): Promise<void> {
    try {
      setup = await backend.setup();
    } catch (err) {
      notifyError(userMessage(err, 'No se ha podido actualizar el estado de la aplicación.'));
    }
  }

  /** La orden de cerrar que aún no ha contestado. */
  let locking: Promise<void> = Promise.resolve();

  async function unlock(): Promise<void> {
    // Si se pidiera abrir antes de que conteste la orden de cerrar, Rust podría quedarse cerrado con
    // la interfaz abierta. Y si no se ha llegado a cerrar, no hay que pedir que se identifique.
    await locking;
    if (!setup?.locked) return;
    await backend.unlock?.();
    if (setup) setup = { ...setup, locked: false };
    if (!ready) {
      await refresh().catch(cannotOpen);
      void pullSyncAtStartup();
    }
    void startSpaces();
  }

  // Al volver tras un rato fuera se pide otra vez la huella. Hacer una foto o contestar un mensaje no
  // llega a ese tiempo.
  const AWAY_MS = 3 * 60_000;

  /** La pantalla de cierre se pone antes de esperar la respuesta, para que no se vea lo de debajo. */
  async function lockAfterAbsence(): Promise<void> {
    if (!setup || !backend.lockNow) return;
    const wasLocked = setup.locked;
    setup = { ...setup, locked: true };
    const failed = 'No se ha podido bloquear la aplicación.';
    try {
      if (await backend.lockNow()) return;
      notifyError(failed);
    } catch (err) {
      notifyError(userMessage(err, failed));
    }
    if (setup) setup = { ...setup, locked: wasLocked };
  }

  $effect(() => {
    let hiddenAt = 0;
    const onVisibility = (): void => {
      if (document.hidden) {
        hiddenAt = Date.now();
      } else if (hiddenAt > 0 && Date.now() - hiddenAt > AWAY_MS && setup?.lock) {
        locking = lockAfterAbsence();
      }
      // Si se ha cerrado, se pide al abrir con la huella.
      if (!document.hidden) void locking.then(() => requestSync());
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  });

  let afterWelcome: (() => void) | null = null;

  function finishWelcome(next: 'add' | 'receive' | 'home'): void {
    void attempt('No se ha podido guardar. Prueba otra vez.', async () => {
      await backend.finishSetup();
      await reloadSetup();
      afterWelcome = () => {
        if (next === 'add') go({ name: 'add' });
        if (next === 'receive') receiving = true;
      };
      // Vuelve al principio del asistente, y `onPop` lo cambia por Inicio.
      history.go(view.name === 'welcome' ? -view.step : 0);
    });
  }

  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  function notify(message: string): void {
    toast = message;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), 6000);
  }

  function notifyError(message: string): void {
    errorNotice = message;
  }

  let recipeLoadSeq = 0;
  let servingsScaleSeq = 0;

  async function loadRecipe(id: string): Promise<void> {
    const loadReq = ++recipeLoadSeq;
    const scaleReq = ++servingsScaleSeq;
    scaled = null;
    nutrition = null;
    goal = null;
    answeredGoal = null;
    suggestions = [];
    const item = recipes.find((entry) => entry.doc.id === id);
    if (!item) return;
    try {
      const [nextScaled, nextNutrition] = await Promise.all([
        backend.scaleRecipe(item.doc, item.doc.servings_base),
        backend.analyzeNutrition(item.doc),
      ]);
      if (loadReq !== recipeLoadSeq || !('id' in view) || view.id !== id) return;
      if (scaleReq === servingsScaleSeq) scaled = nextScaled;
      nutrition = nextNutrition;
    } catch (err) {
      if (loadReq !== recipeLoadSeq || !('id' in view) || view.id !== id) return;
      notifyError(userMessage(err, 'No se ha podido cargar la receta.'));
    }
  }

  async function changeServings(servings: number): Promise<void> {
    const item = current;
    if (!item) return;
    const loadReq = recipeLoadSeq;
    const scaleReq = ++servingsScaleSeq;
    try {
      const next = await backend.scaleRecipe(item.doc, servings);
      if (
        loadReq !== recipeLoadSeq ||
        scaleReq !== servingsScaleSeq ||
        !('id' in view) ||
        view.id !== item.doc.id
      ) {
        return;
      }
      scaled = next;
    } catch (err) {
      if (
        loadReq !== recipeLoadSeq ||
        scaleReq !== servingsScaleSeq ||
        !('id' in view) ||
        view.id !== item.doc.id
      ) {
        return;
      }
      notifyError(userMessage(err, 'No se han podido ajustar las cantidades.'));
    }
  }

  async function attempt(fallback: string, action: () => Promise<void>): Promise<void> {
    try {
      await action();
    } catch (err) {
      notifyError(userMessage(err, fallback));
    }
  }

  function forOthers(shared: RecipeSpaceMark[]): string {
    return `para las demás personas de ${spaceNames(shared)}`;
  }

  async function savedFromForm(item: RecipeCardItem, message: string): Promise<void> {
    await attempt('No se ha podido actualizar la lista de recetas.', async () => {
      await refresh();
      finishForm(item.doc.id);
      const shared = current?.spaces ?? [];
      notify(
        shared.length > 0
          ? `${message}. También cambia ${forOthers(shared)}.`
          : message,
      );
      if (shared.length > 0) requestSync(true);
    });
  }

  function pickGoal(next: SubstitutionGoal): void {
    const item = current;
    if (!item) return;
    void attempt('No se ha podido mirar esa opción.', async () => {
      goal = next;
      answeredGoal = null;
      suggestions = [];
      const loadReq = recipeLoadSeq;
      const found = await backend.suggestVariants(item.doc, next);
      // Puede haberse elegido otra opción u otra receta mientras respondía.
      if (loadReq !== recipeLoadSeq || goal !== next) return;
      suggestions = found;
      answeredGoal = next;
    });
  }

  function saveVariant(): void {
    const item = current;
    const chosen = goal;
    if (!item || !chosen || savingVariant) return;
    savingVariant = true;
    void attempt('No se ha podido guardar.', async () => {
      try {
        const created = await backend.saveVariantAsNewRecipe(item.doc, chosen, suggestions);
        await refresh();
        go({ name: 'recipe', id: created.doc.id });
        notify('Guardada como receta nueva');
      } finally {
        savingVariant = false;
      }
    });
  }

  function putPhoto(file: File): void {
    const item = current;
    if (!item) return;
    void attempt('No se ha podido poner la foto.', async () => {
      await backend.attachPhotoDataUrl(item.doc.id, await photoToJpeg(file, 1600));
      await refresh();
      const shared = item.spaces ?? [];
      notify(shared.length > 0 ? `Foto guardada. También cambia ${forOthers(shared)}.` : 'Foto guardada');
      if (shared.length > 0) requestSync(true);
    });
  }

  function remove(alsoFromSpaces: boolean): void {
    const item = current;
    if (!item || removing) return;
    const shared = (item.spaces ?? []).filter((mark) => mark.mine);
    removing = true;
    void attempt('No se ha podido borrar.', async () => {
      try {
        if (alsoFromSpaces) {
          for (const mark of shared) {
            await backend.retireRecipeFromSpace?.(item.doc.id, mark.space_id);
          }
        }
        await backend.deleteRecipe(item.doc.id);
        await refresh();
      } catch (err) {
        removing = false;
        // Puede haberse quitado ya de algún buzón.
        if (shared.length > 0) await refresh().catch(() => undefined);
        throw err;
      }
      // Si sigue en un buzón, se queda a la vista, ya sin poder corregirla.
      if (recipes.some((entry) => entry.doc.id === item.doc.id)) removing = false;
      else back();
      notify(
        shared.length > 0 && !alsoFromSpaces
          ? `Ya no está entre tus recetas. Sigue en ${spaceNames(shared)}.`
          : 'Receta borrada',
      );
      if (shared.length > 0) {
        void refreshSpaces().catch(() => undefined);
        requestSync(true);
      }
    });
  }

  function rateRecipe(rating: number | null): void {
    const item = current;
    if (!item) return;
    void attempt('No se ha podido guardar la valoración.', async () => {
      showUpdated(await backend.setFamilyRating(item.doc.id, rating));
    });
  }

  async function markCurrentCooked(): Promise<void> {
    const item = current;
    if (!item) return;
    await attempt('No se ha podido apuntar que la cocinaste.', async () => {
      const updated = await backend.markCooked(item.doc.id);
      showUpdated(updated);
      notify(
        `¡Apuntado! Cocinada ${updated.times_cooked} ${updated.times_cooked === 1 ? 'vez' : 'veces'}`,
      );
    });
  }

  function received(result: ImportResult): void {
    mailboxRefreshTick += 1;
    void attempt('No se ha podido actualizar la lista de recetas.', async () => {
      await refresh();
      if ('id' in view && result.saved.some((item) => 'id' in view && item.doc.id === view.id)) {
        await loadRecipe(view.id);
      }
    });
  }
</script>

{#if setup?.locked}
  <LockView way={setup.way} onUnlock={unlock} />
{/if}

<div bind:this={screenEl} inert={setup?.locked}>
  {#if view.name === 'cook' && cookingDoc && !openFailed}
    <main class="app-main alone">
      <ActiveCookingView
        recipe={cookingDoc}
        ingredients={scaled?.ingredients.map((entry) => entry.item.display_text)}
        onSetWakeLock={(enabled) => backend.setCookingWakeLock(enabled)}
        onMarkCooked={markCurrentCooked}
        onExit={back}
      />
    </main>
  {:else}
    <div class={['app-shell', { 'no-nav': tab === null }]}>
      <!-- Este `div` no se quita nunca y tiene que tener caja propia (sin `display: contents`). Con
           Chrome 134 en Android, un menú añadido directamente a `.app-shell` a la vez que cambia la
           pantalla se ve, pero no llega a los lectores de pantalla. -->
      <div>
        {#if tab !== null}
          <BottomNav
            active={tab}
            showBook={backend.canMakeBook}
            onSelect={(next) => {
              if (next !== tab) go({ name: next });
            }}
          />
        {/if}
      </div>

      <main class={['app-main', { alone: tab === null }]}>
        {#if openFailed}
          <div class="page">
            <h1>No hemos podido abrir tus recetas</h1>
            <p class="lead" role="alert">
              No las hemos borrado. Pulsa «Probar otra vez». Si sigue igual,
              {backend.runtimeKind === 'tauri'
                ? 'cierra la aplicación y vuelve a abrirla.'
                : 'cierra esta página y vuelve a abrirla.'}
            </p>
            <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={retryOpen}>
              Probar otra vez
            </button>
          </div>
        {:else if view.name === 'welcome' && setup}
          <WelcomeView
            {backend}
            {setup}
            step={view.step}
            onStep={(step) => go({ name: 'welcome', step })}
            onBack={back}
            onLockChanged={() => void reloadSetup()}
            onDone={finishWelcome}
          />
        {:else if !ready || !setup}
          <p class="lead" role="status">Abriendo tus recetas…</p>
        {:else if view.name === 'home'}
          <HomeView
            {recipes}
            {ways}
            onAdd={(way) => go({ name: 'add', way, step: 0 })}
            onReceive={() => (receiving = true)}
            onOpen={(id) => go({ name: 'recipe', id })}
            onSeeAll={() => go({ name: 'recipes' })}
            onNotices={backend.listNotices ? () => go({ name: 'notices' }) : undefined}
            {unseen}
          />
        {:else if view.name === 'recipes'}
          <RecipesView
            {backend}
            {recipes}
            onAdd={() => go({ name: 'add' })}
            onOpen={(id) => go({ name: 'recipe', id })}
            spaces={activeSpaces}
            filter={view.filter}
            onFilter={(filter) => {
              // Se guarda en la entrada del historial para encontrarlo igual al volver de una receta.
              view = { name: 'recipes', filter };
              history.replaceState({ view: { name: 'recipes', filter }, n: entry }, '');
            }}
            onOpenSpace={(space) => go({ name: 'space', space })}
          />
        {:else if view.name === 'notices'}
          <NoticesView
            {backend}
            {spaces}
            {notices}
            busy={spaceBusy}
            run={runSpaceChange}
            onSeen={() => void noticesSeen()}
            onOpen={openNotice}
            onBack={back}
          />
        {:else if view.name === 'spaces'}
          <SpacesView
            {backend}
            {spaces}
            panel={view.panel}
            busy={spaceBusy}
            sync={syncState}
            run={runSpaceChange}
            onGo={(panel) => go({ name: 'spaces', panel })}
            onOpen={(space) => go({ name: 'space', space })}
            onCreated={(space) => replace({ name: 'space', space })}
            onInvite={(link) => replace({ name: 'join', link })}
            onBack={back}
          />
        {:else if view.name === 'join'}
          {#key view.link}
            <JoinSpaceView
              {backend}
              link={view.link}
              {spaces}
              busy={spaceBusy}
              run={runSpaceChange}
              onOpenSpace={(space) => replace({ name: 'space', space })}
              onBack={back}
            />
          {/key}
        {:else if view.name === 'space' && openSpace}
          {const panel = $derived(openSpace.status === 'active' ? view.panel : undefined)}
          {#if panel === 'people' || panel === 'person'}
            <SpacePeopleView
              {backend}
              space={openSpace}
              member={view.member}
              busy={spaceBusy}
              run={runSpaceChange}
              onOpen={(member) =>
                openSpace && go({ name: 'space', space: openSpace.space_id, panel: 'person', member })}
              onBack={back}
            />
          {:else if panel === 'invite'}
            <SpaceInviteView
              {backend}
              space={openSpace}
              busy={spaceBusy}
              run={runSpaceChange}
              onNotify={notify}
              onBack={back}
            />
          {:else if panel === 'add'}
            <SpaceAddRecipesView
              {backend}
              space={openSpace}
              {recipes}
              busy={spaceBusy}
              run={runSpaceChange}
              onAdd={() => go({ name: 'add' })}
              onBack={back}
            />
          {:else}
            {#key openSpace.space_id}
              <SpaceDetailView
                {backend}
                space={openSpace}
                {panel}
                busy={spaceBusy}
                run={runSpaceChange}
                onGo={(next) => openSpace && go({ name: 'space', space: openSpace.space_id, panel: next })}
                onSeeRecipes={() => openSpace && go({ name: 'recipes', filter: openSpace.space_id })}
                onPaste={() => go({ name: 'spaces', panel: 'paste' })}
                onBack={back}
              />
            {/key}
          {/if}
        {:else if view.name === 'put' && current}
          <PutInSpaceView
            item={current}
            spaces={activeSpaces}
            busy={spaceBusy}
            onPut={(space) => void putInSpace(space)}
            onBack={back}
          />
        {:else if view.name === 'add'}
          <AddRecipeView
            {backend}
            {voice}
            {ways}
            way={view.way}
            step={view.step ?? 0}
            onGo={(way, step) => go({ name: 'add', way, step })}
            onReceive={() => (receiving = true)}
            onBack={back}
            onSaved={(item) => void savedFromForm(item, 'Receta guardada')}
          />
        {:else if view.name === 'edit'}
          <EditRecipeView
            {backend}
            {voice}
            recipeId={view.id}
            sharedIn={spaceNames(current?.spaces ?? [])}
            onBack={back}
            onSaved={(item) => void savedFromForm(item, 'Cambios guardados')}
          />
        {:else if view.name === 'book'}
          <BookView
            {backend}
            {recipes}
            panel={view.panel}
            onGo={(panel) => go({ name: 'book', panel })}
            onBack={back}
            onAdd={() => go({ name: 'add' })}
          />
        {:else if view.name === 'settings'}
          <SettingsView
            {backend}
            {recipes}
            panel={view.panel}
            {setup}
            onLockChanged={() => void reloadSetup()}
            onGo={(panel) => go({ name: 'settings', panel })}
            onBack={back}
            onNotify={notify}
            onRestored={refresh}
            onSyncConflicts={enqueueSyncConflicts}
            {mailboxRefreshTick}
            onSpaces={hasSpaces ? () => go({ name: 'spaces' }) : undefined}
            extra={extraSettings}
          />
        {:else if view.name === 'recipe' && current}
          <RecipeDetailView
            item={current}
            {scaled}
            {nutrition}
            selectedGoal={goal}
            {answeredGoal}
            {suggestions}
            {savingVariant}
            onBack={back}
            onServingsChange={(servings) => void changeServings(servings)}
            onSelectGoal={pickGoal}
            onSaveVariant={saveVariant}
            onPhoto={putPhoto}
            onSend={() => (sending = true)}
            onEdit={() => current && go({ name: 'edit', id: current.doc.id })}
            onDelete={remove}
            onCook={() => current && go({ name: 'cook', id: current.doc.id })}
            onRate={rateRecipe}
            spaces={activeSpaces}
            busy={spaceBusy}
            onPutInSpace={choosePlace}
            onRetire={retire}
            onSaveCopy={backend.saveSpaceRecipeCopy ? () => void saveCopy() : undefined}
          />
        {:else if !removing && (view.name === 'recipe' || view.name === 'put')}
          <div class="page">
            <BackHeader onBack={back} />
            <h1>Esta receta ya no está</h1>
            <p>La han quitado del buzón. Si guardaste una copia en tus recetas, la sigues teniendo.</p>
          </div>
        {:else if view.name === 'space'}
          <div class="page">
            <BackHeader onBack={back} />
            <h1>Este buzón ya no está</h1>
            <p>Lo has quitado de tu lista.</p>
          </div>
        {/if}
      </main>
    </div>
  {/if}
</div>

<p class="visually-hidden" role="status">{spaceBusy ? 'Un momento…' : ''}</p>

<Notices message={toast} error={errorNotice} screen={view} onCloseError={() => (errorNotice = null)} />

<ShareSheetBento
  {backend}
  open={sending}
  recipe={current}
  allRecipes={recipes}
  onClose={() => (sending = false)}
  onNotify={notify}
/>

<ImportBundleModal
  {backend}
  open={importOpen}
  locked={setup?.locked ?? false}
  initialPreview={receiving ? null : activeSyncPreview}
  pendingAfter={receiving ? 0 : Math.max(0, pendingSyncPreviews.length - 1)}
  onClose={() => {
    // Lo que la persona está recibiendo va primero; los avisos de la cola esperan.
    if (receiving) {
      receiving = false;
    } else {
      pendingSyncPreviews = pendingSyncPreviews.slice(1);
      if (pendingSyncPreviews.length === 0) void focusTitleIfLost();
    }
  }}
  onImported={received}
/>

<style>
  .no-nav {
    grid-template-columns: 1fr;
    grid-template-rows: auto 1fr;
  }

  .alone {
    padding-block-end: 1rem;
  }
</style>
