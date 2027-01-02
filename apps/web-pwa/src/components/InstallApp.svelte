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
      <!-- El lector de pantalla solo anuncia lo que entra en una región que ya existía. -->
      <div class="status" role="status">
        {#if started}
          <div class="next">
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
      </div>
    {/if}
    <p>Con ella puedes dictar, hacer fotos a las recetas y preparar el libro.</p>
  {:else if device === 'iphone'}
    {#if APP_STORE_URL}
      <a class="btn-pill btn-primary-tangerine main-action" href={APP_STORE_URL}>
        Instalar desde la App Store
      </a>
    {:else}
      <p class="soon">Para iPhone, pronto en la App Store.</p>
      <button type="button" class="btn-pill btn-neutral main-action" onclick={onTry}>
        Usar la versión web
      </button>
      <p>Mientras llega, aquí puedes escribir tus recetas y cocinar con ellas, pero no dictarlas.</p>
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

  /* Con la letra muy grande en una pantalla estrecha, menos margen para que las palabras quepan.
     Con letra normal queda el margen de siempre. */
  .install .main-action {
    padding-inline: clamp(8px, 100vw - 15rem, min(1.25rem, 28px));
    overflow-wrap: anywhere;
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

  /* Vacía no debe sumar separación. */
  .status:empty {
    margin-block-end: -0.8rem;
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
    padding: clamp(8px, 100vw - 15rem, 1rem);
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
    grid-template-columns: minmax(0, 1fr);
    flex: 1 1 11rem;
    gap: 0.3rem;
    min-inline-size: 0;
    overflow-wrap: anywhere;
  }

  .scan strong {
    font-size: 1.15rem;
  }
</style>
