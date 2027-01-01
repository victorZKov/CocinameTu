<script lang="ts">
  import InstallApp from '../components/InstallApp.svelte';
  import PhoneCodeDialog from '../components/PhoneCodeDialog.svelte';
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';
  import type { WasmPwaBackend } from '../wasmBackend.js';
  import shotCook from '../assets/pantalla-cocinar.webp';
  import shotHome from '../assets/pantalla-inicio.webp';
  import shotPhoto from '../assets/pantalla-foto.webp';
  import shotRecipe from '../assets/pantalla-receta.webp';
  import shotSend from '../assets/pantalla-enviar.webp';

  interface Props {
    backend: WasmPwaBackend;
    onGo: (path: string) => void;
  }

  let { backend, onGo }: Props = $props();
  let connecting = $state(false);

  const features = [
    {
      title: 'Haz una foto a la libreta',
      text: 'La aplicación lee la receta en papel y la guarda con sus ingredientes y sus pasos.',
      image: shotPhoto,
      alt: 'Pantalla para añadir una receta con una foto',
    },
    {
      title: 'Cocina paso a paso',
      text: 'Un paso en cada pantalla, con letra grande. El reloj te avisa cuando pasa el tiempo.',
      image: shotCook,
      alt: 'Pantalla de un paso de la receta con letra grande',
    },
    {
      title: '¿Hoy sois más en casa?',
      text: 'Di cuántas personas coméis y las cantidades cambian solas.',
      image: shotRecipe,
      alt: 'Pantalla de una receta con el número de personas',
    },
    {
      title: 'Envíasela a tus hijos',
      text: 'Por WhatsApp o por correo. La abren sin instalar nada.',
      image: shotSend,
      alt: 'Pantalla para enviar una receta',
    },
  ];
</script>

<div class="site">
  <SiteHeader {onGo} onPhoneCode={() => (connecting = true)} />

  <main>
    <section class="hero">
      <div class="hero-text">
        <h1>Las recetas de tu familia, siempre a mano</h1>
        <p class="big">Guárdalas en el móvil con una foto y cocínalas paso a paso.</p>
        <InstallApp onTry={() => onGo('/app')} />
        <p class="promise">Gratis, sin publicidad y sin registrarse.</p>
      </div>
      <img class="phone" src={shotHome} alt="La aplicación con una receta para hoy" width="390" height="780" />
    </section>

    {#each features as feature (feature.title)}
      <section class="feature">
        <div>
          <h2>{feature.title}</h2>
          <p class="big">{feature.text}</p>
        </div>
        <img
          class="phone"
          src={feature.image}
          alt={feature.alt}
          width="390"
          height="780"
          loading="lazy"
        />
      </section>
    {/each}

    <section class="book">
      <h2>Y un libro con todas</h2>
      <p class="big">
        Junta tus recetas en un libro con tapas y dedicatoria, listo para llevar a una imprenta.
      </p>
    </section>

    <section class="last">
      <h2>Empieza por la receta que más te piden</h2>
      <InstallApp onTry={() => onGo('/app')} />
      <p>Tus recetas se guardan en tu móvil. Solo las ve la persona a la que se las envíes.</p>
    </section>
  </main>
  <SiteFooter {onGo} />
</div>

<PhoneCodeDialog
  {backend}
  open={connecting}
  onClose={() => (connecting = false)}
  onConnected={() => onGo('/app')}
/>

<style>
  .site {
    max-inline-size: 1080px;
    margin-inline: auto;
    padding-inline: 1.1rem;
    padding-block-end: 3rem;
  }

  main {
    display: flex;
    flex-direction: column;
    gap: clamp(2.5rem, 7vw, 5rem);
  }

  h1 {
    font-size: clamp(2.1rem, 6vw, 3.4rem);
  }

  h2 {
    font-size: clamp(1.6rem, 4vw, 2.3rem);
  }

  .big {
    font-size: 1.2rem;
  }

  .hero,
  .feature {
    display: grid;
    gap: 1.6rem;
    align-items: center;
  }

  .hero-text,
  .feature > div,
  .book,
  .last {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  .hero {
    padding-block-start: 0.6rem;
  }

  .promise {
    font-weight: 700;
    color: var(--color-mint-ink);
  }

  .phone {
    justify-self: center;
    inline-size: min(76%, 18rem);
    block-size: auto;
    border: 8px solid var(--text-primary);
    border-radius: 2.4rem;
    box-shadow: 0 18px 40px rgba(30, 25, 22, 0.18);
  }

  .book,
  .last {
    padding: clamp(1.4rem, 5vw, 3rem);
    border-radius: var(--radius-bento);
  }

  .book {
    background: var(--color-berry-ink);
    color: #fff;
  }

  .book h2 {
    color: #fff;
  }

  .last {
    background: var(--color-tangerine-soft);
  }

  @media (min-width: 768px) {
    .hero {
      grid-template-columns: 1.2fr 0.8fr;
    }

    .feature {
      grid-template-columns: 1fr 1fr;
    }

    .feature:nth-of-type(even) .phone {
      order: -1;
    }
  }
</style>
