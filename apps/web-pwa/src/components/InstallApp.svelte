<script lang="ts">
  import {
    ANDROID_FILE_URL,
    APP_STORE_URL,
    GOOGLE_PLAY_URL,
    visitorDevice,
  } from '../appLinks.js';
  import { SITE_QR_PATH, SITE_QR_SIZE } from '../siteQr.js';

  let { onTry }: { onTry: () => void } = $props();

  const device = visitorDevice();
  let started = $state(false);
</script>

{#snippet androidLink()}
  {#if GOOGLE_PLAY_URL}
    <a class="android" href={GOOGLE_PLAY_URL}>Descargar para Android</a>
  {:else}
    <a class="android" href={ANDROID_FILE_URL} download="CocinameTu.apk">Descargar para Android</a>
  {/if}
{/snippet}

<div class="install">
  {#if device === 'android'}
    {#if GOOGLE_PLAY_URL}
      <a class="btn-pill btn-primary-tangerine main-action" href={GOOGLE_PLAY_URL}>
        Instalar desde Google Play
      </a>
    {:else}
      <a
        class="btn-pill btn-primary-tangerine main-action"
        href={ANDROID_FILE_URL}
        download="CocinameTu.apk"
        onclick={() => (started = true)}
      >
        Instalar la aplicación
      </a>
      {#if started}
        <div class="next" role="status">
          <strong>Se está descargando. Después:</strong>
          <ol>
            <li>Abre el archivo <strong>CocinameTu.apk</strong> cuando avise el móvil</li>
            <li>
              Si el móvil dice que no puede instalar aplicaciones de esta procedencia, pulsa
              <strong>«Ajustes»</strong> y permítelo
            </li>
            <li>Pulsa <strong>«Instalar»</strong></li>
          </ol>
        </div>
      {/if}
    {/if}
    <p>Con ella puedes dictar, hacer fotos a las recetas y preparar el libro.</p>
  {:else if device === 'iphone'}
    {#if APP_STORE_URL}
      <a class="btn-pill btn-primary-tangerine main-action" href={APP_STORE_URL}>
        Instalar desde la App Store
      </a>
    {:else}
      <p class="soon">La aplicación para iPhone llegará pronto a la App Store.</p>
      <p>
        Mientras, puedes escribir y cocinar tus recetas en la versión web. Para dictar, hacer fotos a
        las recetas y preparar el libro hace falta la aplicación.
      </p>
      <button type="button" class="btn-pill btn-neutral main-action" onclick={onTry}>
        Usar la versión web
      </button>
    {/if}
    {@render androidLink()}
  {:else}
    <div class="scan">
      <svg
        viewBox="0 0 {SITE_QR_SIZE} {SITE_QR_SIZE}"
        shape-rendering="crispEdges"
        role="img"
        aria-label="Código para abrir cocinametu.es en el móvil"
      >
        <rect width="100%" height="100%" fill="#fff" />
        <path d={SITE_QR_PATH} fill="#1E1916" />
      </svg>
      <div>
        <strong>Instálala en tu móvil</strong>
        <p>Apunta aquí con la cámara del móvil, o entra desde él en cocinametu.es</p>
        <p class="lead">
          {#if APP_STORE_URL && GOOGLE_PLAY_URL}
            Para iPhone y Android.
          {:else}
            Ya está para Android. Para iPhone, pronto.
          {/if}
        </p>
      </div>
    </div>
    {@render androidLink()}
  {/if}
</div>

<style>
  .install {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
    inline-size: min(100%, 30rem);
  }

  .android {
    align-self: center;
    display: inline-flex;
    align-items: center;
    min-block-size: 3rem;
    color: var(--text-primary);
    font-weight: 700;
  }

  .soon {
    font-weight: 700;
  }

  .next {
    padding: 1rem 1.2rem;
    border-radius: var(--radius-md);
    background: var(--color-saffron-soft);
  }

  ol {
    margin: 0.5rem 0 0;
    padding-inline-start: 1.3rem;
    display: grid;
    gap: 0.4rem;
  }

  .scan {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 1.2rem;
    padding: 1rem;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-card);
  }

  .scan svg {
    flex: none;
    inline-size: 8.5rem;
  }

  .scan div {
    display: grid;
    flex: 1 1 11rem;
    gap: 0.3rem;
  }

  .scan strong {
    font-size: 1.15rem;
  }
</style>
