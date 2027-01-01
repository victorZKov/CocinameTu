<script lang="ts">
  import { AppShell } from '@recetario/ui-shared';
  import WebSettings from './components/WebSettings.svelte';
  import LegalView from './routes/LegalView.svelte';
  import PublicLandingView from './routes/PublicLandingView.svelte';
  import PublicMailboxSubmitView from './routes/PublicMailboxSubmitView.svelte';
  import PublicShareViewerView from './routes/PublicShareViewerView.svelte';
  import TechnicalView from './routes/TechnicalView.svelte';
  import { WasmPwaBackend } from './wasmBackend.js';

  type Route =
    | { kind: 'landing' | 'app' | 'technical' | 'mailbox' | 'privacy' | 'legal' }
    | { kind: 'share'; shareId: string; fragmentHash: string };

  const backend = new WasmPwaBackend();

  const titles: Record<Route['kind'], string> = {
    landing: 'CocinameTu · Las recetas de tu familia, siempre a mano',
    app: 'Mis recetas · CocinameTu',
    technical: 'Información técnica · CocinameTu',
    mailbox: 'CocinameTu',
    privacy: 'Privacidad · CocinameTu',
    legal: 'Aviso legal · CocinameTu',
    share: 'Te han enviado una receta · CocinameTu',
  };

  function readRoute(): Route {
    const { pathname, hash } = window.location;
    if (pathname === '/app' || pathname.startsWith('/app/')) return { kind: 'app' };
    const page = pathname.replace(/\/$/, '');
    if (page === '/tecnico') return { kind: 'technical' };
    if (page === '/privacidad') return { kind: 'privacy' };
    if (page === '/aviso-legal') return { kind: 'legal' };
    const share = /^\/s\/([^/]+)\/?$/.exec(pathname);
    if (share?.[1]) {
      return { kind: 'share', shareId: decodeURIComponent(share[1]), fragmentHash: hash };
    }
    if (/^\/m\/[^/]+\/?$/.test(pathname)) return { kind: 'mailbox' };
    return { kind: 'landing' };
  }

  let route = $state.raw<Route>(readRoute());
  /** Al traer las recetas del móvil se vuelve a montar la aplicación para que las lea. */
  let loads = $state(0);

  function go(path: string): void {
    history.pushState({}, '', path);
    route = readRoute();
    window.scrollTo(0, 0);
  }

  $effect(() => {
    document.title = titles[route.kind];
  });

  $effect(() => {
    const sync = (): void => {
      route = readRoute();
    };
    window.addEventListener('popstate', sync);
    window.addEventListener('hashchange', sync);
    return () => {
      window.removeEventListener('popstate', sync);
      window.removeEventListener('hashchange', sync);
    };
  });
</script>

{#if route.kind === 'app'}
  {#key loads}
    <AppShell {backend}>
      {#snippet extraSettings()}
        <WebSettings {backend} onReload={() => (loads += 1)} onGoHome={() => go('/')} />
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
  <PublicMailboxSubmitView onGo={go} />
{:else if route.kind === 'technical'}
  <TechnicalView onGo={go} />
{:else if route.kind === 'privacy' || route.kind === 'legal'}
  <LegalView page={route.kind} onGo={go} />
{:else}
  <PublicLandingView {backend} onGo={go} />
{/if}
