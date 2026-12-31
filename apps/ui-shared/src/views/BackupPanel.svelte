<script lang="ts">
  import BackupStatusCard from '../components/BackupStatusCard.svelte';
  import type { BackupStatusView, LinkedBrowserView, RecipeCardItem } from '../types.js';

  interface Props {
    status: BackupStatusView | null;
    recipes: RecipeCardItem[];
    linkedBrowsers?: LinkedBrowserView[];
    exportingBackup: boolean;
    mailboxInviteLink: string | null;
    onExportBackup: (passphrase: string | null) => void;
    onCreateMailbox: (boxId: string) => void;
    onSubmitToMailbox: (inviteUrl: string, recipeId: string) => void;
    onImportShareFragment: (blobHexOrBase64: string, fragmentKey: string) => void;
    onPairWebQr?: (relayUrl: string, qrUri: string, deviceLabel: string) => void;
    onRevokeLinkedBrowser?: (channelId: string) => void;
  }

  let {
    status,
    recipes,
    linkedBrowsers = [],
    exportingBackup,
    mailboxInviteLink,
    onExportBackup,
    onCreateMailbox,
    onSubmitToMailbox,
    onImportShareFragment,
    onPairWebQr,
    onRevokeLinkedBrowser,
  }: Props = $props();

  let boxIdInput = $state('libro-navidad-familia');
  let targetInviteInput = $state('');
  let selectedRecipeId = $state('');
  let webdavUrl = $state('https://nextcloud.familia.local/remote.php/dav/files/familia');
  let shareFragmentKey = $state('');
  let shareBlobBase64 = $state('');
  let relayPairUrl = $state('https://cocinametu.es');
  let qrPairUriInput = $state('');
  let browserLabelInput = $state('Portátil Familiar · cocinametu.es');

  $effect(() => {
    if (!selectedRecipeId && recipes[0]) {
      selectedRecipeId = recipes[0].doc.id;
    }
  });
</script>

<div class="settings-stack">
  <header>
    <h1>Copias Soberanas, Biometría y Buzón Post-Cuántico</h1>
    <p class="sub">
      Tus datos viven en tu SQLite local. Comparte o respalda con criptografía híbrida `X-Wing` (`X25519 + ML-KEM-768`) y `XChaCha20-Poly1305`.
    </p>
  </header>

  {#if status}
    <div class="bento-grid-2">
      <div class="bento-card bento-mint">
        <span class="kicker">Entorno de Ejecución</span>
        <strong>{status.runtime_label}</strong>
        <p class="small">{status.active_recipes_count} recetas activas en almacenamiento local</p>
      </div>
      <div class="bento-card bento-saffron">
        <span class="kicker">Motor IA en Dispositivo</span>
        <strong>{status.local_ai_status}</strong>
        <p class="small">Cero llamadas a APIs de IA en la nube</p>
      </div>
    </div>
  {/if}

  <BackupStatusCard
    {status}
    exporting={exportingBackup}
    onExportNow={onExportBackup}
  />

  {#if onPairWebQr}
    <section class="bento-card qr-pair-card" aria-labelledby="pair-web-heading">
      <div class="pair-head">
        <div>
          <span class="badge-pill badge-tangerine">FaceID / Huella · X-Wing + ML-DSA-65</span>
          <h2 id="pair-web-heading">Vincular Web (`cocinametu.es`)</h2>
          <p class="small">
            Escanea o pega el código `cocinametu://pair?s=...&amp;h=...` mostrado en el ordenador para abrir el área privada con cifrado extremo a extremo.
          </p>
        </div>
      </div>

      <div class="pair-grid">
        <div class="field-group">
          <label for="qr-uri-pair-input">Código QR escaneado (`cocinametu://pair`)</label>
          <input
            id="qr-uri-pair-input"
            type="text"
            bind:value={qrPairUriInput}
            placeholder="cocinametu://pair?s=session_id&h=blake3_pk_web"
          />
        </div>
        <div class="field-group">
          <label for="qr-relay-url-input">Servidor Relay</label>
          <input id="qr-relay-url-input" type="url" bind:value={relayPairUrl} />
        </div>
        <div class="field-group">
          <label for="qr-device-label-input">Etiqueta del navegador</label>
          <input id="qr-device-label-input" type="text" bind:value={browserLabelInput} />
        </div>
      </div>

      <div>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine"
          disabled={!qrPairUriInput.trim()}
          onclick={() => {
            onPairWebQr(relayPairUrl.trim(), qrPairUriInput.trim(), browserLabelInput.trim());
            qrPairUriInput = '';
          }}
        >
          Confirmar con Biometría y Vincular Web
        </button>
      </div>

      {#if linkedBrowsers.length > 0}
        <div class="linked-list">
          <h3>Navegadores vinculados</h3>
          {#each linkedBrowsers as b (b.channel_id)}
            <div class="linked-row {b.revoked ? 'is-revoked' : ''}">
              <div>
                <strong>{b.device_label}</strong>
                <span class="small">
                  Canal `{b.channel_id}` · Seq #{b.last_synced_seq} · {b.revoked ? 'Revocado' : 'Activo E2EE'}
                </span>
              </div>
              {#if !b.revoked && onRevokeLinkedBrowser}
                <button
                  type="button"
                  class="btn-pill btn-primary-berry"
                  onclick={() => onRevokeLinkedBrowser(b.channel_id)}
                >
                  Revocar acceso
                </button>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </section>
  {/if}

  <div class="bento-grid-2">
    <section class="bento-card mailbox-card" aria-labelledby="mailbox-heading">
      <span class="badge-pill badge-berry">KEM Híbrido X-Wing (1.216 B)</span>
      <h2 id="mailbox-heading">Buzón Familiar Colaborativo</h2>
      <p class="small">
        Crea un buzón para que primos, tíos o abuelos envíen sus recetas al libro desde el navegador verificando `#blake3_256(pubkey)` contra ataques MITM.
      </p>

      <div class="field-group">
        <label for="mailbox-box-id">Identificador del buzón</label>
        <input id="mailbox-box-id" type="text" bind:value={boxIdInput} />
      </div>

      <button
        type="button"
        class="btn-pill btn-primary-berry"
        onclick={() => onCreateMailbox(boxIdInput)}
      >
        Generar Buzón Post-Cuántico
      </button>

      {#if mailboxInviteLink}
        <div class="invite-out bento-saffron">
          <strong>Enlace de invitación anti-MITM:</strong>
          <code>{mailboxInviteLink}</code>
        </div>
      {/if}

      <hr class="sep" />

      <div class="field-group">
        <label for="mailbox-invite-target">Enviar una receta a un enlace `#pk_hash`</label>
        <input
          id="mailbox-invite-target"
          type="url"
          bind:value={targetInviteInput}
          placeholder="https://.../m/libro-familia#blake3_hash"
        />
      </div>

      <div class="field-group">
        <label for="mailbox-recipe-select">Receta a encapsular con X-Wing</label>
        <select id="mailbox-recipe-select" bind:value={selectedRecipeId}>
          {#each recipes as r (r.doc.id)}
            <option value={r.doc.id}>{r.doc.title}</option>
          {/each}
        </select>
      </div>

      <button
        type="button"
        class="btn-pill btn-soft-mint"
        disabled={!targetInviteInput.trim() || !selectedRecipeId}
        onclick={() => onSubmitToMailbox(targetInviteInput, selectedRecipeId)}
      >
        Sellar con X-Wing y Enviar al Buzón
      </button>
    </section>

    <section class="bento-card nas-card" aria-labelledby="nas-share-heading">
      <span class="badge-pill badge-tangerine">WebDAV / NAS &amp; Enlaces #key</span>
      <h2 id="nas-share-heading">Abrir Enlace Familiar `#key` o Configurar NAS</h2>

      <div class="field-group">
        <label for="share-blob-b64">Paquete cifrado (`base64url` o blob recibido)</label>
        <textarea
          id="share-blob-b64"
          rows="2"
          bind:value={shareBlobBase64}
          placeholder="Pega el payload opaco si recibiste un paquete offline"
        ></textarea>
      </div>

      <div class="field-group">
        <label for="share-frag-key">Clave del fragmento `#key`</label>
        <input
          id="share-frag-key"
          type="text"
          bind:value={shareFragmentKey}
          placeholder="#base64url_256bit_key"
        />
      </div>

      <button
        type="button"
        class="btn-pill btn-primary-tangerine"
        disabled={!shareBlobBase64.trim() || !shareFragmentKey.trim()}
        onclick={() => onImportShareFragment(shareBlobBase64.trim(), shareFragmentKey.trim())}
      >
        Descifrar e Importar en Local
      </button>

      <hr class="sep" />

      <div class="field-group">
        <label for="webdav-endpoint">Servidor propio WebDAV / Nextcloud / S3</label>
        <input id="webdav-endpoint" type="url" bind:value={webdavUrl} />
      </div>
      <p class="small">
        Las copias automáticas se suben ya cifradas con `Argon2id` + `XChaCha20-Poly1305`.
      </p>
    </section>
  </div>
</div>

<style>
  .settings-stack {
    display: flex;
    flex-direction: column;
    gap: 1.15rem;
  }

  h1 {
    font-size: clamp(1.45rem, 2.6vw, 1.85rem);
  }

  h2 {
    font-size: 1.15rem;
  }

  .sub,
  .small {
    color: var(--text-secondary);
    font-size: 0.88rem;
  }

  .kicker {
    display: block;
    font-size: 0.76rem;
    font-weight: 800;
    color: var(--text-secondary);
    margin-block-end: 0.2rem;
  }

  .mailbox-card,
  .nas-card,
  .qr-pair-card {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }

  .pair-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 0.65rem;
  }

  .linked-list {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    border-block-start: 1px solid var(--border-subtle);
    padding-block-start: 0.75rem;
  }

  .linked-list h3 {
    font-size: 0.98rem;
  }

  .linked-row {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.65rem;
    padding: 0.65rem 0.85rem;
    border-radius: var(--radius-md);
    background: var(--bg-canvas);
    border: 1px solid var(--border-subtle);
  }

  .linked-row span {
    display: block;
  }

  .linked-row.is-revoked {
    opacity: 0.55;
  }

  @media (max-width: 720px) {
    .bento-grid-2 {
      grid-template-columns: 1fr;
    }
  }

  .field-group {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .field-group label {
    font-size: 0.8rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .field-group input,
  .field-group select,
  .field-group textarea {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-canvas);
    padding: 0.6rem 0.85rem;
    color: var(--text-primary);
  }

  .invite-out {
    padding: 0.75rem;
    border-radius: var(--radius-sm);
    font-size: 0.8rem;
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }

  .sep {
    border: 0;
    border-block-start: 1px solid var(--border-subtle);
    margin-block: 0.35rem;
  }
</style>
