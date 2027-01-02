<script lang="ts">
  import { visitorDevice } from '../appLinks.js';

  let { onInstall }: { onInstall: () => void } = $props();

  const offer = visitorDevice() === 'android';
</script>

{#if offer}
  <aside aria-label="Instalar la aplicación">
    <p>
      <strong>Estás en la versión web, que tiene menos opciones.</strong>
      Para dictar, hacer fotos a las recetas y preparar el libro, instala la aplicación.
    </p>
    <button type="button" class="btn-pill btn-primary-tangerine" onclick={onInstall}>
      Instalar la aplicación
    </button>
  </aside>
{/if}

<style>
  aside {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1rem;
    padding: 0.85rem 1.1rem;
    background: var(--color-saffron-soft);
    color: var(--text-primary);
  }

  p {
    margin: 0;
    max-inline-size: 62ch;
  }

  /* Con la letra muy grande el botón encoge y parte su texto en vez de salirse de la pantalla. */
  button {
    flex: 1 1 auto;
    min-inline-size: 0;
    padding-inline: clamp(8px, 100vw - 15rem, min(1.25rem, 28px));
    overflow-wrap: anywhere;
  }
</style>
