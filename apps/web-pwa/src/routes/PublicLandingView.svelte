<script lang="ts">
  import { APP_STORE_URL } from '../appLinks.js';
  import InstallApp from '../components/InstallApp.svelte';
  import PeopleDemo from '../components/PeopleDemo.svelte';
  import PhoneCodeDialog from '../components/PhoneCodeDialog.svelte';
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';
  import SpokenRecipe from '../components/SpokenRecipe.svelte';
  import type { WasmPwaBackend } from '../wasmBackend.js';
  import shotCook from '../assets/pantalla-cocinar.webp';

  interface Props {
    backend: WasmPwaBackend;
    onGo: (path: string) => void;
  }

  let { backend, onGo }: Props = $props();
  let connecting = $state(false);

  const questions = [
    {
      ask: '¿Cuánto cuesta?',
      answer: 'Nada. No tiene publicidad y no hay que registrarse.',
    },
    {
      ask: '¿Quién puede ver mis recetas?',
      answer: 'Se guardan en tu móvil. Solo las ve la persona a la que se las envíes.',
    },
    {
      ask: '¿Hace falta internet?',
      answer:
        'Para guardar recetas y cocinar, no. Sí hace falta para enviar una por WhatsApp o para traerla de una página.',
    },
    {
      ask: '¿Puedo dictar en cualquier móvil?',
      answer:
        'En casi todos los recientes, con la aplicación instalada. Si el tuyo no puede, no verás el botón de dictar, y podrás hacer una foto o escribirla.',
    },
    {
      ask: '¿Y si cambio de móvil?',
      answer: 'En Ajustes puedes guardar una copia de todas tus recetas y abrirla en el móvil nuevo.',
    },
    ...(APP_STORE_URL
      ? []
      : [
          {
            ask: '¿Hay aplicación para iPhone?',
            answer:
              'Todavía no está en la App Store. Mientras llega, puedes usar la versión web: escribes o pegas tus recetas y cocinas con ellas. No permite dictar, hacer fotos a las recetas ni preparar el libro.',
          },
        ]),
  ];
</script>

<div class="site">
  <div class="wrap"><SiteHeader {onGo} onPhoneCode={() => (connecting = true)} /></div>

  <main>
    <section class="hero">
      <!-- El orden del HTML es el del móvil; en pantallas anchas lo recoloca la rejilla. -->
      <h1>Cuenta tu receta en voz alta y queda escrita</h1>
      <div class="cloth"><SpokenRecipe /></div>
      <div class="get"><InstallApp onTry={() => onGo('/app')} /></div>
      <p class="promise">Gratis, sin publicidad y sin registrarse.</p>
      <p class="big about">
        CocinameTu guarda en el móvil las recetas de tu familia. Tú las cuentas y la aplicación las
        ordena.
      </p>
    </section>

    <section class="wrap pair">
      <div class="sheet" aria-hidden="true">
        <strong>Croquetas de Lola</strong>
        <span>1 litro de leche</span>
        <span>150 g de jamón</span>
        <span>100 g de harina</span>
        <span>mantequilla, un buen trozo</span>
        <span>Remover sin parar, que no se pegue!</span>
      </div>
      <div class="text">
        <h2>¿Las tienes en una libreta?</h2>
        <p class="big">
          Haz una foto a la hoja y la aplicación copia lo que pone. Si alguna palabra no se entiende
          bien, la corriges antes de guardar.
        </p>
        <p>También puedes escribirlas, pegarlas o traerlas de una página de internet.</p>
      </div>
    </section>

    <section class="people">
      <div class="wrap pair">
        <div class="text">
          <h2>¿Hoy sois más a la mesa?</h2>
          <p class="big">Di cuántos coméis y las cantidades cambian solas. Pruébalo aquí.</p>
        </div>
        <PeopleDemo {backend} />
      </div>
    </section>

    <section class="wrap pair cook">
      <div class="text">
        <h2>Cocina sin perderte</h2>
        <p class="big">
          Un solo paso en cada pantalla, con letra grande. Si hay que esperar, pones el reloj y te
          avisa.
        </p>
      </div>
      <img
        class="phone"
        src={shotCook}
        alt="Un paso de la receta en letra grande, con un reloj de 45 minutos"
        width="390"
        height="780"
        loading="lazy"
      />
    </section>

    <section class="send">
      <div class="wrap pair">
        <div class="text">
          <h2>Te la piden y la envías</h2>
          <p class="big">
            Por WhatsApp o por correo. Quien la recibe la abre y la cocina sin instalar nada.
          </p>
        </div>
        <div class="chat" role="group" aria-label="Ejemplo de conversación">
          <p class="theirs">
            <span class="visually-hidden">Te escriben:</span>
            ¿Cómo hacías las lentejas? A mí no me salen igual
          </p>
          <div class="mine">
            <span class="visually-hidden">Tú respondes:</span>
            <strong>Lentejas de mamá</strong>
            <span>Para 4 personas</span>
            <span class="open">Ver la receta</span>
          </div>
          <p class="mine">
            <span class="visually-hidden">Tú respondes:</span>
            Hazlas a fuego lento, ahí está el truco
          </p>
        </div>
      </div>
    </section>

    <section class="wrap pair">
      <div class="book" aria-hidden="true">
        <span>Las recetas de Carmen</span>
        <small>Para mis hijos y mis nietos</small>
      </div>
      <div class="text">
        <h2>Haz un libro con todas</h2>
        <p class="big">
          Elige las recetas, la tapa y la dedicatoria. La aplicación prepara el libro para que lo
          lleves a una imprenta.
        </p>
      </div>
    </section>

    <section class="wrap questions">
      <h2>Lo que suelen preguntar</h2>
      <div>
        {#each questions as item (item.ask)}
          <details name="preguntas">
            <summary>{item.ask}</summary>
            <p>{item.answer}</p>
          </details>
        {/each}
      </div>
    </section>

    <section class="last">
      <div>
        <h2>Empieza por la receta que más te piden</h2>
        <InstallApp onTry={() => onGo('/app')} />
      </div>
    </section>
  </main>
  <div class="wrap"><SiteFooter {onGo} /></div>
</div>

<PhoneCodeDialog
  {backend}
  open={connecting}
  onClose={() => (connecting = false)}
  onConnected={() => onGo('/app')}
/>

<style>
  @font-face {
    font-family: 'Gochi Hand';
    font-display: swap;
    src: url('../../../ui-shared/assets/fonts/gochi-hand-latin.woff2') format('woff2');
  }

  .site {
    --side: max(1.1rem, calc((100vw - 1120px) / 2));
    /* Mantel de cuadros: dos tandas de rayas que se cruzan. */
    --cloth:
      linear-gradient(90deg, rgba(255, 107, 53, 0.55) 50%, transparent 50%),
      linear-gradient(rgba(255, 107, 53, 0.55) 50%, transparent 50%);

    overflow-x: clip;
  }

  .wrap {
    padding-inline: var(--side);
  }

  main {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: clamp(3.5rem, 9vw, 7rem);
  }

  h1 {
    font-size: clamp(2.2rem, 11vw, 4.6rem);
    font-weight: 800;
    line-height: 0.98;
  }

  h2 {
    font-size: clamp(2.1rem, 6.5vw, 3.2rem);
    font-weight: 800;
    line-height: 1.02;
  }

  .big {
    font-size: clamp(1.2rem, 2vw, 1.35rem);
  }

  .hero,
  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2rem;
  }

  .text {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: center;
    gap: 1.1rem;
  }

  .text {
    max-inline-size: 34rem;
  }

  /* En el móvil, primero lo que se explica y después la imagen. */
  .pair > :is(.sheet, .book) {
    order: 1;
  }

  .promise {
    font-weight: 700;
    color: var(--color-mint-ink);
  }

  .cloth,
  .last {
    background-color: #fffaf3;
    background-image: var(--cloth);
    background-size: 4.5rem 4.5rem;
  }

  .cloth {
    display: grid;
    place-items: center;
    padding: 1.4rem 0.9rem;
  }

  .pair > * {
    min-inline-size: 0;
  }

  /* Hoja de libreta: papel cuadriculado y letra a mano. */
  .sheet {
    --rule: min(3.1rem, 9vw);

    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-self: center;
    inline-size: min(100%, 25rem);
    padding: 1.4rem 1.2rem 2.4rem calc(var(--rule) + 0.9rem);
    overflow-wrap: anywhere;
    background:
      linear-gradient(
        90deg,
        transparent var(--rule),
        #e58a9b var(--rule) calc(var(--rule) + 0.1rem),
        transparent calc(var(--rule) + 0.1rem)
      ),
      linear-gradient(#bcd6ea 1px, transparent 1px) 0 0 / 100% 1.25rem,
      linear-gradient(90deg, #bcd6ea 1px, transparent 1px) 0 0 / 1.25rem 100%,
      #fff;
    box-shadow: 0 12px 26px rgba(30, 25, 22, 0.2);
    color: #23408e;
    font-family: 'Gochi Hand', var(--font-sans);
    font-size: 1.6rem;
    line-height: 2.5rem;
    rotate: -3deg;
  }

  .sheet strong {
    font-size: 2rem;
    font-weight: 400;
    text-decoration: underline;
    text-underline-offset: 0.2em;
  }

  .people {
    padding-block: clamp(2.5rem, 7vw, 5rem);
    background: var(--color-saffron);
  }

  .phone {
    justify-self: center;
    inline-size: min(72%, 17rem);
    block-size: auto;
    border: 8px solid var(--text-primary);
    border-radius: 2.4rem;
  }

  .send {
    padding-block: clamp(2.5rem, 7vw, 5rem);
    background: var(--color-mint-ink);
    color: #fff;
  }

  .send h2 {
    color: inherit;
  }

  .chat {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.7rem;
    color: var(--text-primary);
    font-size: 1.15rem;
  }

  .theirs,
  .mine {
    min-inline-size: 0;
    max-inline-size: 85%;
    overflow-wrap: anywhere;
    padding: 0.8rem 1.1rem;
    border-radius: 1.2rem;
  }

  .theirs {
    justify-self: start;
    border-end-start-radius: 0.2rem;
    background: #fff;
  }

  .mine {
    justify-self: end;
    border-end-end-radius: 0.2rem;
    background: #d6f5e6;
  }

  div.mine {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    inline-size: min(17rem, 100%);
  }

  .mine strong {
    font-family: var(--font-display);
    font-size: 1.5rem;
  }

  .open {
    margin-block-start: 0.5rem;
    color: var(--color-mint-ink);
    font-weight: 700;
    text-decoration: underline;
  }

  .book {
    display: grid;
    align-content: space-between;
    justify-self: center;
    inline-size: min(72%, 17rem);
    aspect-ratio: 3 / 4;
    padding: 2rem min(1.4rem, 5vw) 1.6rem min(2.6rem, 11vw);
    border-radius: 0.3rem 0.8rem 0.8rem 0.3rem;
    background: linear-gradient(90deg, rgba(0, 0, 0, 0.28) 0 1.1rem, transparent 1.1rem)
      var(--color-berry-ink);
    box-shadow:
      0.5rem 0.5rem 0 -0.1rem #fff,
      0.6rem 0.6rem 0 0 var(--color-berry-ink),
      0 1.5rem 2.4rem rgba(60, 10, 25, 0.3);
    color: #fff;
    font-family: var(--font-display);
    font-size: min(2.5rem, 11vw);
    font-weight: 800;
    line-height: 1;
    overflow-wrap: anywhere;
  }

  .book > * {
    min-inline-size: 0;
  }

  .book small {
    font-family: var(--font-sans);
    font-size: 1rem;
    font-weight: 500;
    line-height: 1.3;
  }

  .questions {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-items: start;
    gap: 1.5rem;
  }

  details {
    border-block-end: 2px solid var(--border-subtle);
  }

  summary {
    padding-block: 1.1rem;
    font-size: 1.25rem;
    font-weight: 700;
    cursor: pointer;
  }

  details p {
    max-inline-size: 38rem;
    padding-block-end: 1.3rem;
    font-size: 1.15rem;
  }

  .last {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    place-items: center;
    padding: clamp(2.5rem, 8vw, 5.5rem) 1.1rem;
  }

  .last > div {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1.4rem;
    inline-size: min(100%, 35rem);
    padding: clamp(1.5rem, 5vw, 2.6rem);
    border-radius: var(--radius-bento);
    background: var(--bg-canvas);
  }

  /* En el móvil, título, demostración y botón de instalar caben en la primera pantalla. */
  @media (max-width: 859px) {
    .hero {
      gap: 0.6rem;
    }

    .hero > :not(.cloth) {
      margin-inline: var(--side);
    }

    .hero h1 {
      font-size: clamp(1.6rem, 7.6vw, 3.4rem);
      line-height: 1.04;
      text-wrap: balance;
    }

    .cloth {
      padding: 0.4rem 0.7rem;
    }
  }

  @media (min-width: 860px) {
    /* La primera y la última fila centran el texto junto a la demostración. */
    .hero {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
      grid-template-rows: 1fr repeat(4, auto) 1fr;
      grid-template-areas:
        '. cloth'
        'title cloth'
        'about cloth'
        'get cloth'
        'promise cloth'
        '. cloth';
      gap: 1.1rem 2rem;
    }

    .hero > :not(.cloth) {
      margin-inline-start: var(--side);
    }

    .hero h1 {
      grid-area: title;
      padding-block-start: 0.9rem;
    }

    .about {
      grid-area: about;
    }

    .get {
      grid-area: get;
    }

    .promise {
      grid-area: promise;
      padding-block-end: 1.9rem;
    }

    .cloth {
      grid-area: cloth;
      padding: 3rem 2.5rem;
      border-start-start-radius: 2rem;
      border-end-start-radius: 2rem;
    }

    .pair {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
      align-items: center;
      gap: 4rem;
    }

    .pair > :is(.sheet, .book) {
      order: 0;
    }

    .pair > .phone {
      order: -1;
    }

    .questions {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1.6fr);
      gap: 4rem;
    }
  }
</style>
