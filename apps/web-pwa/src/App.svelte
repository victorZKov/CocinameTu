<script lang="ts">
  import { AppShell, focusContent, prepareCoverForSharing, userMessage } from '@recetario/ui-shared';
  import { tick } from 'svelte';
  import { downloadBase64File, downloadBytes } from './browserDownload.js';
  import EphemeralBanner from './components/EphemeralBanner.svelte';
  import InstallBanner from './components/InstallBanner.svelte';
  import SiteFooter from './components/SiteFooter.svelte';
  import SiteHeader from './components/SiteHeader.svelte';
  import VaultRecoveryBanner from './components/VaultRecoveryBanner.svelte';
  import WebSettings from './components/WebSettings.svelte';
  import { handleEphemeralBeforeUnload, shouldWarnBeforeUnload } from './ephemeralSession.js';
  import LegalView from './routes/LegalView.svelte';
  import PublicLandingView from './routes/PublicLandingView.svelte';
  import PublicMailboxSubmitView from './routes/PublicMailboxSubmitView.svelte';
  import PublicShareViewerView from './routes/PublicShareViewerView.svelte';
  import SpaceInviteView from './routes/SpaceInviteView.svelte';
  import TechnicalView from './routes/TechnicalView.svelte';
  import { WasmPwaBackend, type WebVaultState } from './wasmBackend.js';

  type Route =
    | { kind: 'landing' | 'app' | 'technical' | 'privacy' | 'legal' | 'invalid' }
    | { kind: 'share'; shareId: string; fragmentHash: string }
    | { kind: 'mailbox'; boxId: string; fragmentHash: string }
    | { kind: 'space'; spaceId: string; fragmentHash: string };

  const backend = new WasmPwaBackend();

  const titles: Record<Exclude<Route['kind'], 'app'>, string> = {
    landing: 'CocinameTu · Las recetas de tu familia, siempre a mano',
    technical: 'Información técnica · CocinameTu',
    mailbox: 'Envía tu receta al libro familiar · CocinameTu',
    space: 'Te han invitado a un buzón de recetas · CocinameTu',
    privacy: 'Privacidad · CocinameTu',
    legal: 'Aviso legal · CocinameTu',
    share: 'Te han enviado una receta · CocinameTu',
    invalid: 'Enlace no válido · CocinameTu',
  };

  function safeDecodeSegment(segment: string): string | null {
    try {
      const decoded = decodeURIComponent(segment).trim();
      return decoded.length > 0 ? decoded : null;
    } catch {
      return null;
    }
  }

  function readRoute(): Route {
    const { pathname, hash } = window.location;
    if (pathname === '/app' || pathname.startsWith('/app/')) return { kind: 'app' };
    const page = pathname.replace(/\/$/, '');
    if (page === '/tecnico') return { kind: 'technical' };
    if (page === '/privacidad') return { kind: 'privacy' };
    if (page === '/aviso-legal') return { kind: 'legal' };
    const share = /^\/s\/([^/]+)\/?$/.exec(pathname);
    if (share?.[1]) {
      const shareId = safeDecodeSegment(share[1]);
      if (!shareId) return { kind: 'invalid' };
      return { kind: 'share', shareId, fragmentHash: hash };
    }
    const mailbox = /^\/m\/([^/]+)\/?$/.exec(pathname);
    if (mailbox?.[1]) {
      const boxId = safeDecodeSegment(mailbox[1]);
      if (!boxId) return { kind: 'invalid' };
      return { kind: 'mailbox', boxId, fragmentHash: hash };
    }
    const space = /^\/b\/([^/]+)\/?$/.exec(pathname);
    if (space?.[1]) {
      const spaceId = safeDecodeSegment(space[1]);
      if (!spaceId) return { kind: 'invalid' };
      return { kind: 'space', spaceId, fragmentHash: hash };
    }
    return { kind: 'landing' };
  }

  let route = $state.raw<Route>(readRoute());
  /** Al traer las recetas del móvil se vuelve a montar la aplicación para que las lea. */
  let loads = $state(0);
  let vaultState = $state<WebVaultState>(backend.getVaultState());
  let ephemeralActionBusy = $state(false);
  let ephemeralActionError = $state('');
  let vaultRecoveryBusy = $state(false);
  let vaultRecoveryError = $state('');
  const SAVED_HERE = 'Tus recetas se guardan en este equipo.';
  /** Resultado de lo que se acaba de hacer. */
  let done = $state('');

  /** La dirección sin `#`, para distinguir otra página de un salto dentro de la misma. */
  let pathname = window.location.pathname;
  let address = pathname + window.location.hash;

  async function showRoute(): Promise<void> {
    // Cocinar añade una entrada al historial con la misma dirección: al volver de ella no hay que
    // leer la ruta otra vez, porque la receta se descargaría de nuevo y se perdería lo elegido.
    const next = window.location.pathname + window.location.hash;
    if (next === address) return;
    address = next;
    route = readRoute();
    if (window.location.pathname === pathname) return;
    done = '';
    pathname = window.location.pathname;
    await tick();
    focusMain();
  }

  /** Para que el lector de pantalla y el teclado sigan desde el contenido y no desde el principio. */
  function focusMain(): void {
    const main = document.querySelector('main');
    // Sin desplazar: la página ya está donde tiene que estar.
    if (main) focusContent(main, { preventScroll: true });
  }

  /** Al volver a montar la aplicación se pierden la ventana y el foco: hay que decir qué ha pasado. */
  async function showPhoneRecipes(): Promise<void> {
    loads += 1;
    window.scrollTo(0, 0);
    done = 'Han llegado las recetas de tu móvil.';
    await tick();
    focusTitle();
  }

  /** La aplicación recién montada pinta el título cuando ha leído las recetas: se espera a que salga. */
  function focusTitle(): void {
    const focus = (): boolean => {
      const title = document.querySelector<HTMLElement>('main h1');
      if (title) focusContent(title, { preventScroll: true });
      return title !== null;
    };
    if (focus()) return;
    const observer = new MutationObserver(() => {
      if (focus()) observer.disconnect();
    });
    observer.observe(document.body, { childList: true, subtree: true });
  }

  function go(path: string): void {
    history.pushState({}, '', path);
    window.scrollTo(0, 0);
    void showRoute();
  }

  /** El aviso desaparece con su botón: se dice qué ha pasado y el foco pasa al contenido. */
  async function confirmDone(message: string): Promise<void> {
    done = message;
    await tick();
    focusMain();
  }

  function closePersistError(): void {
    backend.clearPersistError();
    void confirmDone('Aviso cerrado.');
  }

  async function retryVaultFromBanner(): Promise<void> {
    if (vaultRecoveryBusy) return;
    vaultRecoveryBusy = true;
    vaultRecoveryError = '';
    try {
      const opened = await backend.retryOpenVault();
      if (opened) {
        loads += 1;
        await confirmDone('Ya se han abierto tus recetas.');
      } else {
        vaultRecoveryError =
          'Las recetas guardadas siguen sin poder abrirse. Puedes descargar una copia o empezar vacío.';
      }
    } catch (err) {
      vaultRecoveryError = userMessage(err, 'No se ha podido reintentar la apertura.');
    } finally {
      vaultRecoveryBusy = false;
    }
  }

  async function downloadRawVaultFromBanner(): Promise<void> {
    if (vaultRecoveryBusy) return;
    vaultRecoveryBusy = true;
    vaultRecoveryError = '';
    try {
      const raw = await backend.readRawUnreadableVaultBytes();
      if (!raw || raw.byteLength === 0) {
        vaultRecoveryError = 'No hay ningún archivo guardado en este navegador.';
        return;
      }
      downloadBytes('cocinametu-copia-sin-abrir.enc', raw, 'application/octet-stream');
    } catch (err) {
      vaultRecoveryError = userMessage(err, 'No se ha podido descargar la copia.');
    } finally {
      vaultRecoveryBusy = false;
    }
  }

  async function resetVaultFromBanner(): Promise<void> {
    if (vaultRecoveryBusy) return;
    vaultRecoveryBusy = true;
    vaultRecoveryError = '';
    try {
      await backend.resetUnreadableVault(true);
      loads += 1;
      await confirmDone('Has empezado de nuevo, sin recetas.');
    } catch (err) {
      vaultRecoveryError = userMessage(err, 'No se ha podido empezar vacío.');
    } finally {
      vaultRecoveryBusy = false;
    }
  }

  async function enableRememberFromBanner(): Promise<void> {
    if (ephemeralActionBusy) return;
    ephemeralActionBusy = true;
    ephemeralActionError = '';
    try {
      await backend.setPersistenceMode('remember_encrypted');
      await confirmDone(SAVED_HERE);
    } catch (err) {
      ephemeralActionError = userMessage(
        err,
        'No se ha podido activar el guardado en este equipo.',
      );
    } finally {
      ephemeralActionBusy = false;
    }
  }

  async function exportRecipesFromBanner(): Promise<void> {
    if (ephemeralActionBusy) return;
    ephemeralActionBusy = true;
    ephemeralActionError = '';
    try {
      const recipes = await backend.listRecipes();
      if (recipes.length === 0) {
        ephemeralActionError = 'Todavía no hay recetas para guardar.';
        return;
      }
      const covers: Record<string, string> = {};
      for (const recipe of recipes) {
        if (!recipe.cover_data_url) continue;
        const reduced = await prepareCoverForSharing(recipe.cover_data_url);
        if (reduced) covers[recipe.doc.id] = reduced;
      }
      const exported = await backend.exportCocinaFile(
        {
          recipe_ids: recipes.map((recipe) => recipe.doc.id),
          bundle_title: 'Copia de mis recetas',
          shared_by: null,
          covers,
        },
        null,
      );
      if (exported.bytes_b64) {
        downloadBase64File(
          exported.filename,
          exported.bytes_b64,
          'application/vnd.cocinametu.bundle',
        );
      }
    } catch (err) {
      ephemeralActionError = userMessage(err, 'No se ha podido guardar la copia.');
    } finally {
      ephemeralActionBusy = false;
    }
  }

  // En `/app` el título lo pone `AppShell` según la pantalla.
  $effect(() => {
    if (route.kind !== 'app') document.title = titles[route.kind];
  });

  $effect(() => {
    vaultState = backend.getVaultState();
    return backend.subscribeState((next) => {
      // Si después se elige no guardar, la confirmación anterior deja de ser cierta.
      if (next.persistenceMode === 'ephemeral_ram' && done === SAVED_HERE) done = '';
      vaultState = next;
    });
  });

  $effect(() => {
    if (!shouldWarnBeforeUnload(vaultState)) return;
    window.addEventListener('beforeunload', handleEphemeralBeforeUnload);
    return () => {
      window.removeEventListener('beforeunload', handleEphemeralBeforeUnload);
    };
  });

  $effect(() => {
    const sync = (): void => void showRoute();
    window.addEventListener('popstate', sync);
    window.addEventListener('hashchange', sync);
    return () => {
      window.removeEventListener('popstate', sync);
      window.removeEventListener('hashchange', sync);
    };
  });
</script>

{#if route.kind === 'app'}
  <InstallBanner onInstall={() => go('/')} />
  {#if vaultState.vaultCorruptOrUnreadable}
    <VaultRecoveryBanner
      busy={vaultRecoveryBusy}
      error={vaultRecoveryError}
      onRetry={() => void retryVaultFromBanner()}
      onDownloadRaw={() => void downloadRawVaultFromBanner()}
      onConfirmReset={() => void resetVaultFromBanner()}
    />
  {/if}
  {#if vaultState.lastPersistError}
    <aside class="persist-error-banner" role="alert" aria-label="Error al guardar recetas">
      <div class="persist-error-copy">
        <strong>Error al guardar en este navegador</strong>
        <p>{vaultState.lastPersistError}</p>
      </div>
      <div class="persist-error-actions">
        {#if vaultState.recipeCount > 0}
          <button
            type="button"
            class="btn-pill btn-neutral"
            aria-disabled={ephemeralActionBusy}
            onclick={() => void exportRecipesFromBanner()}
          >
            Guardar una copia
          </button>
        {/if}
        <button
          type="button"
          class="btn-pill btn-neutral"
          onclick={closePersistError}
        >
          Cerrar aviso
        </button>
      </div>
    </aside>
  {/if}
  {#if vaultState.persistenceMode === 'ephemeral_ram'}
    <EphemeralBanner
      recipeCount={vaultState.recipeCount}
      busy={ephemeralActionBusy}
      error={ephemeralActionError}
      onEnableRemember={() => void enableRememberFromBanner()}
      onExport={() => void exportRecipesFromBanner()}
    />
  {/if}
  <!-- Siempre presente, para que los lectores anuncien el texto cuando llega. -->
  <p class={['done', { shown: done }]} role="status">{done}</p>
  {#key loads}
    <AppShell {backend}>
      {#snippet extraSettings()}
        <WebSettings {backend} onReload={() => void showPhoneRecipes()} onGoHome={() => go('/')} />
      {/snippet}
    </AppShell>
  {/key}
{:else if route.kind === 'share'}
  <PublicShareViewerView
    {backend}
    shareId={route.shareId}
    fragmentHash={route.fragmentHash}
    onGo={go}
  />
{:else if route.kind === 'mailbox'}
  <PublicMailboxSubmitView
    {backend}
    boxId={route.boxId}
    fragmentHash={route.fragmentHash}
    onGo={go}
  />
{:else if route.kind === 'space'}
  <SpaceInviteView spaceId={route.spaceId} fragmentHash={route.fragmentHash} onGo={go} />
{:else if route.kind === 'technical'}
  <TechnicalView onGo={go} />
{:else if route.kind === 'privacy' || route.kind === 'legal'}
  <LegalView page={route.kind} onGo={go} />
{:else if route.kind === 'invalid'}
  <div class="invalid-route">
    <SiteHeader onGo={go} />
    <main class="page">
      <h1>Este enlace no es válido</h1>
      <p>
        Parece que el enlace está cortado o incompleto. Pide a quien te lo envió que te lo mande
        otra vez.
      </p>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine main-action"
        onclick={() => go('/')}
      >
        Volver al inicio
      </button>
    </main>
    <SiteFooter onGo={go} />
  </div>
{:else}
  <PublicLandingView {backend} onGo={go} />
{/if}

<style>
  .invalid-route {
    max-inline-size: 640px;
    margin-inline: auto;
    padding-inline: 1.1rem;
  }

  .done {
    margin: 0;
  }

  .done.shown {
    padding: 0.85rem 1.1rem;
    background: var(--color-mint-soft);
    color: var(--text-primary);
    font-weight: 700;
  }

  .persist-error-banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1rem;
    padding: 0.85rem 1.1rem;
    background: #fff1f0;
    border-block-end: 2px solid var(--color-danger, #b42318);
    color: var(--text-primary);
  }

  .persist-error-copy {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    max-inline-size: 64ch;
  }

  .persist-error-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
