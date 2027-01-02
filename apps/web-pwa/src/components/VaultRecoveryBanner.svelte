<script lang="ts">
  import { ConfirmDialog } from '@recetario/ui-shared';

  interface Props {
    busy: boolean;
    error: string;
    onRetry: () => void;
    onDownloadRaw: () => void;
    onConfirmReset: () => void;
  }

  let { busy, error, onRetry, onDownloadRaw, onConfirmReset }: Props = $props();
  let confirmingReset = $state(false);
</script>

<aside class="vault-recovery" role="alert" aria-label="No se pueden abrir las recetas guardadas">
  <div class="vault-copy">
    <strong>No se han podido abrir tus recetas guardadas</strong>
    <p>
      Hay recetas guardadas en este navegador, pero no se han podido leer. No hemos tocado el
      archivo, para que no pierdas nada.
    </p>
    {#if error}
      <p class="vault-error">{error}</p>
    {/if}
  </div>
  <div class="vault-actions">
    <button type="button" class="btn-pill btn-primary-tangerine" aria-disabled={busy} onclick={onRetry}>
      Reintentar
    </button>
    <button type="button" class="btn-pill btn-neutral" aria-disabled={busy} onclick={onDownloadRaw}>
      Descargar una copia
    </button>
    <button
      type="button"
      class="btn-pill btn-danger"
      aria-disabled={busy}
      onclick={() => {
        if (!busy) confirmingReset = true;
      }}
    >
      Empezar vacío
    </button>
  </div>
</aside>

<ConfirmDialog
  open={confirmingReset}
  question="¿Borrar las recetas que no se abren y empezar vacío?"
  detail="Se borrará el archivo que no se puede abrir. Si quieres conservarlo, descarga antes una copia."
  yes="Sí, empezar vacío"
  no="Cancelar"
  onYes={() => {
    confirmingReset = false;
    onConfirmReset();
  }}
  onNo={() => (confirmingReset = false)}
/>

<style>
  .vault-recovery {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1rem;
    padding: 0.9rem 1.1rem;
    background: #fff1f0;
    border-block-end: 2px solid var(--color-danger, #b42318);
    color: var(--text-primary);
  }

  .vault-copy {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    max-inline-size: 64ch;
  }

  .vault-error {
    color: var(--color-danger, #b42318);
    font-weight: 700;
  }

  .vault-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .btn-danger {
    background: var(--color-danger, #b42318);
    color: #fff;
    border: 0;
  }
</style>
