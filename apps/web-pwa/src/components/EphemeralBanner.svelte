<script lang="ts">
  import { getEphemeralBannerCopy } from '../ephemeralSession.js';

  interface Props {
    recipeCount: number;
    busy: boolean;
    error: string;
    onEnableRemember: () => void;
    onExport: () => void;
  }

  let { recipeCount, busy, error, onEnableRemember, onExport }: Props = $props();
</script>

<aside class="ephemeral-banner" role="status" aria-live="polite" aria-label="Recetas sin guardar">
  <div class="ephemeral-copy">
    <strong>Sin guardado en este equipo</strong>
    <p>{getEphemeralBannerCopy(recipeCount)}</p>
    <p>No las guardes aquí si otras personas usan este ordenador.</p>
    {#if error}
      <p class="ephemeral-error" role="alert">{error}</p>
    {/if}
  </div>
  <div class="ephemeral-actions">
    <button
      type="button"
      class="btn-pill btn-primary-tangerine"
      aria-disabled={busy}
      onclick={onEnableRemember}
    >
      Guardar en este equipo
    </button>
    {#if recipeCount > 0}
      <button type="button" class="btn-pill btn-neutral" disabled={busy} onclick={onExport}>
        Exportar copia (.cocina)
      </button>
    {/if}
  </div>
</aside>

<style>
  .ephemeral-banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1rem;
    padding: 0.85rem 1.1rem;
    background: var(--color-saffron-soft);
    border-block-end: 2px solid var(--color-saffron, #d99b00);
    color: var(--text-primary);
  }

  .ephemeral-copy {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    max-inline-size: 62ch;
  }

  .ephemeral-error {
    color: var(--color-danger, #b42318);
    font-weight: 700;
  }

  .ephemeral-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
