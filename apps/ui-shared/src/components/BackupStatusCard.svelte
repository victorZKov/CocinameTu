<script lang="ts">
  import type { BackupStatusView } from '../types.js';

  interface Props {
    status: BackupStatusView | null;
    exporting?: boolean;
    onExportNow: (passphrase: string | null) => void;
    onOpenSettings?: () => void;
  }

  let {
    status,
    exporting = false,
    onExportNow,
    onOpenSettings,
  }: Props = $props();

  let passphrase = $state('');
</script>

<section class="bento-card sovereignty-card" aria-labelledby="backup-card-heading">
  <div class="sov-head">
    <div>
      <span class="badge-pill badge-mint">iCloud · Google Drive · WebDAV · S3 · .tar.zst</span>
      <h3 id="backup-card-heading">Soberanía de Datos y Copias Cifradas</h3>
    </div>
    {#if status}
      <span class="badge-pill badge-saffron">
        {status.biometric_available ? '🔐 Bóveda Biométrica Activa' : '🔒 Cifrado Local Argon2id'}
      </span>
    {/if}
  </div>

  <p class="sov-desc">
    Snapshot atómico SQLite + multimedia deduplicada por hash (`BLAKE3` / `SHA-256`) con cifrado cuántico-resistente `XChaCha20-Poly1305`.
  </p>

  <div class="export-row">
    <div class="pass-field">
      <label for="backup-passphrase-input">Contraseña maestra opcional (`Argon2id`)</label>
      <input
        id="backup-passphrase-input"
        type="password"
        bind:value={passphrase}
        autocomplete="new-password"
        placeholder="Dejar vacío para .tar.zst sin cifrar"
      />
    </div>

    <button
      type="button"
      class="btn-pill btn-primary-tangerine"
      disabled={exporting}
      onclick={() => onExportNow(passphrase.trim().length > 0 ? passphrase : null)}
    >
      {exporting ? 'Empaquetando...' : 'Exportar copia ahora'}
    </button>

    {#if onOpenSettings}
      <button type="button" class="btn-pill btn-neutral" onclick={onOpenSettings}>
        Buzón Familiar &amp; NAS
      </button>
    {/if}
  </div>
</section>

<style>
  .sovereignty-card {
    display: flex;
    flex-direction: column;
    gap: 0.9rem;
  }

  .sov-head {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: flex-start;
    gap: 0.65rem;
  }

  h3 {
    font-size: 1.15rem;
    margin-block-start: 0.45rem;
  }

  .sov-desc {
    font-size: 0.88rem;
    color: var(--text-secondary);
  }

  .export-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 0.75rem;
  }

  .pass-field {
    flex: 1;
    min-inline-size: 220px;
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .pass-field label {
    font-size: 0.8rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .pass-field input {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-canvas);
    padding: 0.6rem 0.9rem;
    color: var(--text-primary);
  }
</style>
