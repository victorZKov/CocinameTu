<script lang="ts">
  interface Props {
    onAction: (mode: 'ocr' | 'url' | 'manual') => void;
  }

  let { onAction }: Props = $props();
</script>

<section class="bento-card bento-tangerine hero-ocr col-span-full" aria-labelledby="ocr-hero-heading">
  <div class="hero-top">
    <div>
      <span class="hero-pill">Escaneo Offline Gratis</span>
      <h2 id="ocr-hero-heading">Digitaliza cuadernos, recortes o enlaces en segundos</h2>
      <p class="hero-desc">
        Reconocimiento e interpretación 100 % en tu dispositivo, sin subir fotos familiares a servidores de IA.
      </p>
    </div>
  </div>

  <div class="hero-actions">
    <button type="button" class="btn-pill btn-primary-tangerine" onclick={() => onAction('ocr')}>
      <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2"
          stroke="currentColor"
          stroke-width="2.2"
          stroke-linecap="round"
        />
        <circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="2.2" />
      </svg>
      <span>Cámara / Manuscrito</span>
    </button>

    <button type="button" class="btn-pill btn-neutral" onclick={() => onAction('url')}>
      <span>Pegar URL de Web</span>
    </button>

    <button type="button" class="btn-pill btn-neutral" onclick={() => onAction('manual')}>
      <span>Escribir a mano</span>
    </button>
  </div>
</section>

<style>
  .hero-ocr {
    display: flex;
    flex-direction: column;
    gap: 1.1rem;
    padding: 1.4rem;
  }

  .hero-pill {
    display: inline-block;
    background: var(--color-tangerine);
    color: var(--text-on-accent);
    border-radius: var(--radius-pill);
    padding: 0.28rem 0.8rem;
    font-size: 0.78rem;
    font-weight: 800;
    margin-block-end: 0.55rem;
  }

  h2 {
    font-size: clamp(1.25rem, 2.3vw, 1.55rem);
    margin-block-end: 0.35rem;
  }

  .hero-desc {
    color: var(--text-secondary);
    font-size: 0.94rem;
    max-inline-size: 62ch;
  }

  .hero-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.65rem;
  }
</style>
