<script lang="ts">
  import PrivateDesktopWorkspaceView from './routes/PrivateDesktopWorkspaceView.svelte';
  import PublicLandingView from './routes/PublicLandingView.svelte';
  import PublicMailboxSubmitView from './routes/PublicMailboxSubmitView.svelte';
  import PublicShareViewerView from './routes/PublicShareViewerView.svelte';
  import { WasmPwaBackend } from './wasmBackend.js';

  type ActiveRoute =
    | { kind: 'landing' }
    | { kind: 'app' }
    | { kind: 'share'; shareId: string; fragmentHash: string }
    | { kind: 'mailbox'; boxId: string; pkHashFragment: string };

  const backend = new WasmPwaBackend();

  function parseWindowLocation(): ActiveRoute {
    if (typeof window === 'undefined') return { kind: 'landing' };
    const pathname = window.location.pathname || '/';
    const hash = window.location.hash || '';

    if (pathname === '/app' || pathname.startsWith('/app/')) {
      return { kind: 'app' };
    }

    const shareMatch = /^\/s\/([^/]+)\/?$/.exec(pathname);
    if (shareMatch && shareMatch[1]) {
      return {
        kind: 'share',
        shareId: decodeURIComponent(shareMatch[1]),
        fragmentHash: hash,
      };
    }

    const mailboxMatch = /^\/m\/([^/]+)\/?$/.exec(pathname);
    if (mailboxMatch && mailboxMatch[1]) {
      return {
        kind: 'mailbox',
        boxId: decodeURIComponent(mailboxMatch[1]),
        pkHashFragment: hash,
      };
    }

    return { kind: 'landing' };
  }

  let route = $state<ActiveRoute>(parseWindowLocation());

  function syncDocumentTitle(current: ActiveRoute): void {
    if (typeof document === 'undefined') return;
    if (current.kind === 'landing') {
      document.title = 'cocinametu.es — Recetario Familiar Local-First & Post-Cuántico';
    } else if (current.kind === 'app') {
      document.title = 'Área Familiar · cocinametu.es/app';
    } else if (current.kind === 'share') {
      document.title = 'Receta Familiar Cifrada (#key) · cocinametu.es';
    } else if (current.kind === 'mailbox') {
      document.title = `Buzón Familiar (${current.boxId}) · cocinametu.es`;
    }
  }

  function navigateToUrl(targetPathAndHash: string): void {
    if (typeof window !== 'undefined') {
      const parsed = new URL(targetPathAndHash, window.location.origin);
      window.history.pushState({}, '', `${parsed.pathname}${parsed.search}${parsed.hash}`);
    }
    route = parseWindowLocation();
    syncDocumentTitle(route);
  }

  $effect(() => {
    syncDocumentTitle(route);
    if (typeof window === 'undefined') return;
    const onLocationChange = (): void => {
      route = parseWindowLocation();
      syncDocumentTitle(route);
    };
    window.addEventListener('popstate', onLocationChange);
    window.addEventListener('hashchange', onLocationChange);
    return () => {
      window.removeEventListener('popstate', onLocationChange);
      window.removeEventListener('hashchange', onLocationChange);
    };
  });

  async function openDemoCollaborativeMailbox(): Promise<void> {
    const inviteUrl = await backend.createCollaborativeMailbox('libro-abuela');
    navigateToUrl(inviteUrl);
  }
</script>

{#if route.kind === 'app'}
  <PrivateDesktopWorkspaceView
    {backend}
    onNavigateLanding={() => navigateToUrl('/')}
    onOpenMailboxRoute={(inviteUrl) => navigateToUrl(inviteUrl)}
    onOpenShareRoute={(shareUrl) => navigateToUrl(shareUrl)}
  />
{:else if route.kind === 'share'}
  <PublicShareViewerView
    {backend}
    shareId={route.shareId}
    fragmentHash={route.fragmentHash}
    onGoHome={() => navigateToUrl('/')}
    onSavedToPrivateApp={() => navigateToUrl('/app')}
  />
{:else if route.kind === 'mailbox'}
  <PublicMailboxSubmitView
    {backend}
    boxId={route.boxId}
    pkHashFragment={route.pkHashFragment}
    onGoHome={() => navigateToUrl('/')}
  />
{:else}
  <PublicLandingView
    {backend}
    onEnterPrivateApp={() => navigateToUrl('/app')}
    onOpenSampleMailbox={() => void openDemoCollaborativeMailbox()}
  />
{/if}
