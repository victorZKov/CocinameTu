<script lang="ts">
  import { visitorDevice } from '../appLinks.js';
  import InstallApp from '../components/InstallApp.svelte';
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';

  interface Props {
    spaceId: string;
    fragmentHash: string;
    onGo: (path: string) => void;
  }

  let { spaceId, fragmentHash, onGo }: Props = $props();

  const device = visitorDevice();
  let copied = $state('');

  let secret = $derived(fragmentHash.replace(/^#/, ''));
  let complete = $derived(/^[\w-]{22}$/.test(spaceId) && /^[\w-]{43}$/.test(secret));
  // En Android se nombra la aplicación: así ninguna otra puede quedarse con la invitación.
  let appLink = $derived(
    device === 'android'
      ? `intent://cocinametu.es/b/${spaceId}#${secret}#Intent;scheme=https;package=es.cocinametu.app;end`
      : `cocinametu://b/${spaceId}#${secret}`,
  );

  async function copy(): Promise<void> {
    try {
      await navigator.clipboard.writeText(window.location.href);
      copied = 'Invitación copiada.';
    } catch {
      copied = 'No se ha podido copiar. Copia la dirección de la página a mano.';
    }
  }
</script>

<div class="invite">
  <SiteHeader {onGo} />
  <main class="page">
    {#if !complete}
      <h1>Esta invitación está incompleta</h1>
      <p>Pide a quien te la envió que te la mande otra vez.</p>
    {:else}
      <h1>Te han invitado a un buzón de recetas</h1>
      <p>
        Un buzón es un sitio común: ves las recetas que ponen los demás y puedes poner las tuyas.
        Se usa desde la aplicación CocinameTu.
      </p>
      {#if device === 'computer'}
        <p><strong>Abre esta invitación en tu móvil.</strong> En el ordenador no se puede entrar.</p>
      {:else}
        <h2>Si ya tienes CocinameTu</h2>
        <a class="btn-pill btn-primary-tangerine main-action" href={appLink}>Abrir la invitación</a>
      {/if}
      <h2>Si todavía no la tienes</h2>
      <ol>
        <li>Instala la aplicación en tu móvil.</li>
        <li>Vuelve al mensaje que te enviaron y toca otra vez el enlace.</li>
      </ol>
      <InstallApp onTry={() => onGo('/app')} />
      <h2>Si el enlace no abre la aplicación</h2>
      <p>
        Cópialo. Después, en la aplicación, entra en «Ajustes», abre
        «Buzones» y pulsa «Tengo una invitación».
      </p>
      <button type="button" class="btn-pill btn-neutral main-action" onclick={() => void copy()}>
        Copiar la invitación
      </button>
      <p role="status">{copied}</p>
    {/if}
  </main>
  <SiteFooter {onGo} />
</div>

<style>
  .invite {
    max-inline-size: 640px;
    margin-inline: auto;
    padding-inline: 1.1rem;
  }

  .page {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1rem;
    padding-block: 1.5rem 2.5rem;
    overflow-wrap: break-word;
  }

  h1,
  p,
  ol {
    margin: 0;
  }

  h2 {
    margin: 0.8rem 0 0;
    font-size: 1.25rem;
  }

  ol {
    display: grid;
    gap: 0.4rem;
    padding-inline-start: 1.4rem;
  }

  .main-action {
    justify-self: stretch;
    text-align: center;
  }
</style>
