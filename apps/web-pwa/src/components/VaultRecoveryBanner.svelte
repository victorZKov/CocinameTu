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

<aside class="vault-recovery" role="alert" aria-label="Bóveda cifrada ilegible">
  <div class="vault-copy">
    <strong>No se ha podido abrir tu bóveda guardada</strong>
    <p>
      Hay recetas cifradas guardadas en este navegador, pero no se han podido descifrar o leer.
      Conservamos el archivo intacto sin sobrescribirlo para proteger tus datos.
    </p>
    {#if error}
      <p class="vault-error">{error}</p>
    {/if}
  </div>
  <div class="vault-actions">
    <button type="button" class="btn-pill btn-primary-tangerine" disabled={busy} onclick={onRetry}>
      Reintentar
    </button>
    <button type="button" class="btn-pill btn-neutral" disabled={busy} onclick={onDownloadRaw}>
      Descargar copia cifrada
    </button>
    <button
      type="button"
      class="btn-pill btn-danger"
      disabled={busy}
      onclick={() => (confirmingReset = true)}
    >
      Empezar vacío
    </button>
  </div>
</aside>

<ConfirmDialog
  open={confirmingReset}
  question="¿Borrar la bóveda ilegible y empezar vacío?"
  detail="Se eliminará el archivo cifrado anterior que no se puede abrir. Si quieres conservarlo, descarga antes la copia cifrada."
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
