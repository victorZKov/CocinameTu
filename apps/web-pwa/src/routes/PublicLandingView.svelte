<script lang="ts">
  import type { WebPersistenceMode } from '../deviceVault.js';
  import type { QrVisualSession, WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    onEnterPrivateApp: () => void;
    onOpenSampleMailbox: () => void;
  }

  let { backend, onEnterPrivateApp, onOpenSampleMailbox }: Props = $props();

  let qrSession = $state<QrVisualSession | null>(null);
  let secondsLeft = $state(120);
  let persistenceMode = $state<WebPersistenceMode>('ephemeral_ram');
  let qrModalOpen = $state(false);
  let dialogEl: HTMLDialogElement | undefined = $state();
  let stopActiveStream: (() => void) | null = null;
  let rotationCounter = $state(0);

  async function refreshQrSession(): Promise<void> {
    stopActiveStream?.();
    stopActiveStream = null;
    const started = await backend.startQrWebSession(
      () => {
        onEnterPrivateApp();
      },
      () => {
        rotationCounter += 1;
      },
    );
    qrSession = started.session;
    secondsLeft = started.session.ttlSeconds;
    stopActiveStream = started.stopStream;
  }

  $effect(() => {
    persistenceMode = backend.getPersistenceMode();
    void rotationCounter;
    void refreshQrSession();
    return () => {
      stopActiveStream?.();
    };
  });

  // Cuenta atrás de renovación automática cada 120s (TTL estricto en memoria)
  $effect(() => {
    const id = setInterval(() => {
      if (secondsLeft <= 1) {
        rotationCounter += 1;
      } else {
        secondsLeft -= 1;
      }
    }, 1000);
    return () => clearInterval(id);
  });

  $effect(() => {
    if (!dialogEl) return;
    if (qrModalOpen && !dialogEl.open) dialogEl.showModal();
    else if (!qrModalOpen && dialogEl.open) dialogEl.close();
  });

  async function selectPersistence(mode: WebPersistenceMode): Promise<void> {
    persistenceMode = mode;
    await backend.setPersistenceMode(mode);
  }
</script>

<div class="landing-page">
  <header class="site-topbar">
    <div class="brand-lockup">
      <span class="brand-mark" aria-hidden="true"></span>
      <div>
        <strong>cocinametu.es</strong>
        <span>Recetario Familiar · Zero-Cloud-AI</span>
      </div>
    </div>

    <nav class="top-actions" aria-label="Acciones rápidas">
      <a
        href="https://github.com/victorZKov/CocinameTu"
        target="_blank"
        rel="noopener noreferrer"
        class="btn-pill btn-neutral"
      >
        Código Open Source (Rust)
      </a>
      <button
        type="button"
        class="btn-pill btn-neutral"
        onclick={() => {
          qrModalOpen = true;
        }}
      >
        Acceso Familiar QR
      </button>
      <button
        type="button"
        class="btn-pill btn-primary-tangerine"
        onclick={onEnterPrivateApp}
      >
        Abrir Área Familiar →
      </button>
    </nav>
  </header>

  <main class="landing-main" id="landing-content">
    <section class="hero-split" aria-labelledby="hero-main-heading">
      <div class="bento-card hero-copy">
        <div class="pill-cluster">
          <span class="badge-pill badge-tangerine">100 % Local-First</span>
          <span class="badge-pill badge-mint">Cero tokens ni nubes de IA</span>
          <span class="badge-pill badge-berry">Cifrado Post-Cuántico X-Wing</span>
        </div>

        <h1 id="hero-main-heading">
          Los cuadernos de cocina de tu familia, digitalizados en casa y maquetados para imprenta
        </h1>

        <p class="hero-lead">
          Escanea manuscritos con manchas de aceite, calcula anillos nutricionales reales sin alucinaciones, comparte enlaces cifrados de extremo a extremo y genera el libro físico con sangrado y lomo exactos usando Rust y Typst.
        </p>

        <div class="cta-cluster">
          <button
            type="button"
            class="btn-pill btn-primary-tangerine"
            onclick={onEnterPrivateApp}
          >
            Entrar al Workspace Desktop Bento
          </button>
          <button
            type="button"
            class="btn-pill btn-soft-mint"
            onclick={onOpenSampleMailbox}
          >
            Probar Buzón Colaborativo Familiar
          </button>
        </div>

        <div class="download-strip">
          <span>Disponible para:</span>
          <strong>iOS · Android · macOS · Linux · Windows · WebAssembly</strong>
        </div>
      </div>

      <!-- Tarjeta Directa de Acceso Familiar QR Post-Cuántico -->
      <aside class="bento-card bento-saffron qr-access-card" aria-labelledby="qr-card-title">
        <div class="qr-card-head">
          <span class="badge-pill badge-tangerine">X-Wing (X25519 + ML-KEM-768)</span>
          <span class="countdown-chip" aria-live="polite">
            ↻ {secondsLeft}s
          </span>
        </div>

        <h2 id="qr-card-title">Acceso Familiar QR</h2>
        <p class="qr-sub">
          Abre <strong>CocinameTu</strong> en tu móvil → <em>Ajustes → Vincular Web</em> y escanea este código de baja densidad. Sin cuentas ni contraseñas en servidor.
        </p>

        <div class="qr-frame">
          {#if qrSession}
            <svg
              viewBox="0 0 {qrSession.viewBoxSize} {qrSession.viewBoxSize}"
              shape-rendering="crispEdges"
              role="img"
              aria-label="Código QR de acceso familiar post-cuántico"
              class="qr-svg"
            >
              <rect width="100%" height="100%" fill="#FFFFFF" rx="2" />
              <path d={qrSession.pathD} fill="#1E1916" />
            </svg>
          {:else}
            <div class="qr-loading">Generando clave efímera X-Wing...</div>
          {/if}
        </div>

        <div class="ttl-bar" aria-hidden="true">
          <div
            class="ttl-fill"
            style="transform: scaleX({Math.max(0, Math.min(1, secondsLeft / 120))});"
          ></div>
        </div>

        <div class="persistence-toggle" role="group" aria-label="Modo de almacenamiento en este navegador">
          <button
            type="button"
            class="mode-btn"
            aria-pressed={persistenceMode === 'ephemeral_ram'}
            onclick={() => void selectPersistence('ephemeral_ram')}
          >
            <strong>Sesión efímera en RAM</strong>
            <span>Se destruye con `zeroize` al cerrar</span>
          </button>
          <button
            type="button"
            class="mode-btn"
            aria-pressed={persistenceMode === 'remember_encrypted'}
            onclick={() => void selectPersistence('remember_encrypted')}
          >
            <strong>Recordar en este equipo</strong>
            <span>Persistencia cifrada en OPFS / IndexedDB</span>
          </button>
        </div>

        {#if qrSession}
          <code class="uri-preview">{qrSession.qrUri}</code>
        {/if}
      </aside>
    </section>

    <!-- Escaparate Bento 2x2 de los 4 Pilares -->
    <section class="pillars-section" aria-labelledby="pillars-heading">
      <h2 id="pillars-heading">Cuatro pilares para proteger la memoria gastronómica</h2>

      <div class="pillars-grid">
        <article class="bento-card bento-tangerine pillar-card">
          <span class="badge-pill badge-tangerine">Pilar 1 · Zero-Cloud-AI</span>
          <h3>Escaneo IA 100 % Local</h3>
          <p>
            Combina OCR nativo (`VisionKit` / `ML Kit`), modelos integrados del sistema operativo y el parser determinista en Rust `heuristic-nlp` capaz de entender <em>«2 cdas de AOVE»</em> o <em>«1/2 vaso de leche»</em> sin conexión.
          </p>
        </article>

        <article class="bento-card bento-berry pillar-card">
          <span class="badge-pill badge-berry">Pilar 2 · Blind Relay</span>
          <h3>Seguridad Híbrida Post-Cuántica</h3>
          <p>
            Enlaces directos con `XChaCha20-Poly1305` (`#key`), buzones y login QR con `X-Wing` (`ML-KEM-768` FIPS 203) protegidos contra MITM mediante `#blake3_256(pubkey)` y firmas duales `Ed25519 + ML-DSA-65` (FIPS 204).
          </p>
        </article>

        <article class="bento-card bento-saffron pillar-card">
          <span class="badge-pill badge-saffron">Pilar 3 · Imprenta</span>
          <h3>Libro Físico con Typst</h3>
          <p>
            Audita que cada foto supere los `220 DPI` reales en papel y compila en menos de 1 segundo `interior.pdf` (sangrado 3 mm, *gutter* dinámico e índice por ingrediente) y `cover.pdf` con el grosor exacto del lomo.
          </p>
        </article>

        <article class="bento-card bento-mint pillar-card">
          <span class="badge-pill badge-mint">Pilar 4 · Soberanía</span>
          <h3>Copias Soberanas para 20 Años</h3>
          <p>
            Tu recetario es un archivo SQLite abierto respaldado en snapshots `.tar.zst` deduplicados y cifrados con `Argon2id`, exportables a tu propio NAS WebDAV/Nextcloud, iCloud Drive o disco local.
          </p>
        </article>
      </div>
    </section>
  </main>

  <dialog
    bind:this={dialogEl}
    class="bento-dialog qr-modal"
    aria-labelledby="modal-qr-heading"
    onclose={() => {
      qrModalOpen = false;
    }}
  >
    <div class="modal-stack">
      <div class="modal-head">
        <h1 id="modal-qr-heading">Vincular con tu móvil por QR Post-Cuántico</h1>
        <button
          type="button"
          class="btn-pill btn-neutral"
          onclick={() => {
            qrModalOpen = false;
          }}
        >
          Cerrar
        </button>
      </div>
      {#if qrSession}
        <div class="qr-frame modal-qr-frame">
          <svg
            viewBox="0 0 {qrSession.viewBoxSize} {qrSession.viewBoxSize}"
            shape-rendering="crispEdges"
            role="img"
            aria-label="Código QR ampliado de acceso familiar"
            class="qr-svg"
          >
            <rect width="100%" height="100%" fill="#FFFFFF" rx="2" />
            <path d={qrSession.pathD} fill="#1E1916" />
          </svg>
        </div>
        <p class="qr-sub">
          Caduca y rota automáticamente en <strong>{secondsLeft} segundos</strong>.
        </p>
      {/if}
      <div class="modal-actions">
        <button type="button" class="btn-pill btn-neutral" onclick={() => void refreshQrSession()}>
          Renovar QR ahora
        </button>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine"
          onclick={() => {
            qrModalOpen = false;
            onEnterPrivateApp();
          }}
        >
          Continuar en modo local →
        </button>
      </div>
    </div>
  </dialog>
</div>

<style>
  .landing-page {
    max-inline-size: 1280px;
    margin-inline: auto;
    padding: clamp(1rem, 2.5vw, 2rem);
    display: flex;
    flex-direction: column;
    gap: 1.75rem;
  }

  .site-topbar {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
  }

  .brand-lockup {
    display: flex;
    align-items: center;
    gap: 0.75rem;
  }

  .brand-mark {
    inline-size: 18px;
    block-size: 18px;
    border-radius: var(--radius-pill);
    background: var(--color-tangerine);
    box-shadow: 0 0 0 6px var(--color-tangerine-soft);
  }

  .brand-lockup strong {
    display: block;
    font-family: var(--font-display);
    font-size: 1.3rem;
  }

  .brand-lockup span {
    display: block;
    font-size: 0.8rem;
    color: var(--text-secondary);
  }

  .top-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.6rem;
  }

  .landing-main {
    display: flex;
    flex-direction: column;
    gap: 2rem;
  }

  .hero-split {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1.25rem;
    align-items: stretch;
  }

  @media (min-width: 960px) {
    .hero-split {
      grid-template-columns: 1.22fr 0.88fr;
    }
  }

  .hero-copy {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 1.25rem;
    padding: clamp(1.5rem, 3vw, 2.35rem);
  }

  .pill-cluster,
  .cta-cluster {
    display: flex;
    flex-wrap: wrap;
    gap: 0.55rem;
  }

  h1 {
    font-size: clamp(1.85rem, 3.6vw, 2.75rem);
    line-height: 1.12;
  }

  .hero-lead {
    font-size: 1.04rem;
    color: var(--text-secondary);
    max-inline-size: 58ch;
  }

  .download-strip {
    display: flex;
    flex-wrap: wrap;
    gap: 0.45rem;
    font-size: 0.86rem;
    color: var(--text-secondary);
    border-block-start: 1px solid var(--border-subtle);
    padding-block-start: 0.9rem;
  }

  .qr-access-card {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
    padding: 1.4rem;
  }

  .qr-card-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 0.5rem;
  }

  .countdown-chip {
    font-family: var(--font-mono);
    font-size: 0.84rem;
    font-weight: 700;
    background: var(--bg-card);
    border-radius: var(--radius-pill);
    padding: 0.22rem 0.65rem;
  }

  .qr-sub {
    font-size: 0.86rem;
    color: var(--text-secondary);
  }

  .qr-frame {
    align-self: center;
    inline-size: min(230px, 100%);
    aspect-ratio: 1 / 1;
    background: #FFFFFF;
    border-radius: var(--radius-md);
    padding: 0.75rem;
    box-shadow: var(--shadow-bento);
    display: grid;
    place-items: center;
  }

  .modal-qr-frame {
    inline-size: min(280px, 100%);
  }

  .qr-svg {
    inline-size: 100%;
    block-size: 100%;
  }

  .qr-loading {
    font-size: 0.85rem;
    color: var(--text-secondary);
    text-align: center;
  }

  .ttl-bar {
    block-size: 6px;
    border-radius: var(--radius-pill);
    background: rgba(30, 25, 22, 0.10);
    overflow: hidden;
  }

  .ttl-fill {
    block-size: 100%;
    inline-size: 100%;
    background: var(--color-tangerine);
    transform-origin: left center;
    transition: transform 300ms linear;
  }

  .persistence-toggle {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0.5rem;
  }

  @media (max-width: 480px) {
    .persistence-toggle {
      grid-template-columns: 1fr;
    }
  }

  .mode-btn {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.15rem;
    text-align: left;
    padding: 0.55rem 0.7rem;
    border-radius: var(--radius-sm);
    border: 1.5px solid var(--border-subtle);
    background: var(--bg-card);
    cursor: pointer;
    font-size: 0.8rem;
  }

  .mode-btn span {
    font-size: 0.72rem;
    color: var(--text-secondary);
  }

  .mode-btn[aria-pressed='true'] {
    border-color: var(--color-tangerine);
    background: var(--color-tangerine-soft);
  }

  .uri-preview {
    font-size: 0.72rem;
    color: var(--text-secondary);
    background: rgba(255, 255, 255, 0.7);
    padding: 0.35rem 0.6rem;
    border-radius: var(--radius-sm);
  }

  .pillars-section {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  .pillars-section h2 {
    font-size: clamp(1.35rem, 2.4vw, 1.7rem);
  }

  .pillars-grid {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1rem;
  }

  @media (min-width: 720px) {
    .pillars-grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  .pillar-card {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.6rem;
    padding: 1.45rem;
  }

  .pillar-card h3 {
    font-size: 1.22rem;
  }

  .pillar-card p {
    font-size: 0.92rem;
    color: var(--text-secondary);
  }

  dialog.qr-modal[open] .modal-stack {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1rem;
  }

  .modal-head {
    inline-size: 100%;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
  }

  .modal-head h1 {
    font-size: 1.2rem;
  }

  .modal-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.6rem;
  }
</style>
