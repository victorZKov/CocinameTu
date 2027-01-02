<script lang="ts">
  import { Icon } from '@recetario/ui-shared';

  // Lo que se dice y lo que la aplicación escribe. Lo comprueba con el motor real
  // crates/heuristic-nlp/tests/web_home_example.rs: si se cambia aquí, hay que cambiarlo allí.
  const said =
    'Pues lleva lentejas, un chorizo, dos zanahorias, una cebolla y una hoja de laurel, para cuatro. Picas la cebolla y la zanahoria, lo pones todo en la olla con agua y lo cueces a fuego lento.'.split(
      ' ',
    );
  // `after`: palabras que hay que haber oído para que se escriba la línea.
  const ingredients = [
    { text: '300 g de lentejas', after: 3, proposed: true },
    { text: '1 chorizo', after: 5 },
    { text: '2 zanahorias', after: 7 },
    { text: '1 cebolla', after: 9 },
    { text: '1 hoja de laurel', after: 14 },
  ];
  const WORD_MS = 170;
  /** Un momento después de la última palabra, lo propuesto se marca en amarillo. */
  const END = said.length + 5;

  let box: HTMLElement | undefined = $state();
  // Hasta que empieza a escribirse (y siempre sin movimiento) se ve la receta ya terminada.
  let heard = $state(END);
  let timer: ReturnType<typeof setInterval> | undefined;
  // Quien pulsa el botón antes de que empiece sola no quiere que después empiece otra vez.
  let started = false;

  function stop(): void {
    clearInterval(timer);
    heard = END;
  }

  function play(): void {
    started = true;
    clearInterval(timer);
    heard = 0;
    timer = setInterval(() => {
      heard += 1;
      if (heard >= END) clearInterval(timer);
    }, WORD_MS);
  }

  // Empieza cuando la persona la tiene delante, no al abrir la página.
  $effect(() => {
    if (!box || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const seen = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        seen.disconnect();
        if (!started) play();
      },
      // Con mucho zoom la demostración es más alta que la ventana: basta con que su principio
      // haya subido del tercio de abajo.
      { threshold: 0, rootMargin: '0px 0px -30% 0px' },
    );
    seen.observe(box);
    return () => {
      seen.disconnect();
      clearInterval(timer);
    };
  });
</script>

<div class={['demo', { done: heard >= END }]} bind:this={box}>
  <figure class="said">
    <figcaption>
      <span class={['mic', { on: heard < said.length }]}><Icon name="mic" size={22} /></span>
      Tú lo cuentas
    </figcaption>
    <button type="button" class="again-button" onclick={heard < END ? stop : play}>
      {heard < END ? 'Parar' : 'Verlo otra vez'}
    </button>
    <blockquote>
      <p>
        {#each said as word, i (i)}<span class={{ off: i >= heard }}>{word}{' '}</span>{/each}
      </p>
    </blockquote>
  </figure>

  <figure class="written">
    <figcaption>Y queda escrito</figcaption>
    <p class="dish">Lentejas de mamá</p>
    <p class={['people', { off: heard < 16 }]}>Para 4 personas</p>
    <ul>
      {#each ingredients as item (item.text)}
        <li class={{ off: heard < item.after }}>
          <span class={{ mark: item.proposed }}>{item.text}</span>
          {#if item.proposed}<span class="visually-hidden">(no lo dijiste)</span>{/if}
        </li>
      {/each}
    </ul>
    <ol>
      <li class={{ off: heard < 22 }}>Picas la cebolla y la zanahoria.</li>
      <li class={{ off: heard < said.length }}>
        Lo pones todo en la olla con agua y lo cueces a fuego lento
        <span class="mark">durante unos 45 minutos</span>.
        <span class="visually-hidden">(no lo dijiste)</span>
      </li>
    </ol>
    <p class={['key', { off: heard < END }]}>
      <span class="mark">En amarillo</span>, lo que no dijiste<span class="more"
        >: te lo propone y tú decides</span
      >.
    </p>
  </figure>
</div>

<style>
  .demo {
    display: grid;
    justify-items: start;
    inline-size: min(100%, 31rem);
  }

  figure {
    margin: 0;
  }

  figcaption {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    font-weight: 700;
  }

  .said {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    column-gap: 0.6rem;
    position: relative;
    z-index: 1;
    inline-size: 92%;
    padding: 1.1rem 1.3rem 1.3rem;
    border-radius: 1.6rem 1.6rem 1.6rem 0.3rem;
    background: var(--text-primary);
    color: #fff;
  }

  .said figcaption {
    color: var(--color-saffron);
  }

  blockquote {
    flex-basis: 100%;
    margin: 0.5rem 0 0;
    font-size: 1.12rem;
    line-height: 1.5;
  }

  .written {
    justify-self: end;
    inline-size: 92%;
    margin-block-start: -0.7rem;
    padding: 2rem 1.5rem 1.4rem;
    border-radius: 0.4rem;
    background: var(--bg-card);
    box-shadow: 0 14px 30px rgba(90, 30, 5, 0.28);
  }

  .written figcaption {
    color: var(--color-mint-ink);
  }

  .dish {
    margin-block-start: 0.3rem;
    font-family: var(--font-display);
    font-size: 1.9rem;
    font-weight: 700;
    line-height: 1.18;
    letter-spacing: -0.015em;
  }

  .people {
    color: var(--text-secondary);
  }

  ul,
  ol {
    display: grid;
    gap: 0.3rem;
    margin: 0.9rem 0 0;
    font-size: 1.08rem;
  }

  ul {
    padding: 0;
    list-style: none;
    font-weight: 700;
  }

  ol {
    gap: 0.5rem;
    padding-inline-start: 1.4rem;
  }

  .mark {
    margin-inline: -0.08em;
    padding: 0.05em 0.2em;
    border-radius: 0.3em;
    box-decoration-break: clone;
    -webkit-box-decoration-break: clone;
  }

  .key {
    margin-block-start: 1rem;
    color: var(--text-secondary);
  }

  .key .mark {
    color: var(--text-primary);
  }

  /* El margen negativo deja el área de pulsación en 48px sin agrandar la caja. */
  .again-button {
    min-block-size: 48px;
    margin-block: -0.6rem;
    margin-inline-start: auto;
    padding-inline: 0.4rem;
    border: 0;
    border-radius: var(--radius-pill);
    background: none;
    color: #fff;
    font-weight: 700;
    text-decoration: underline;
    cursor: pointer;
  }

  /* El hueco de cada línea está reservado: nada se mueve mientras se escribe. */
  .off {
    opacity: 0;
    translate: 0 0.35rem;
  }

  .said .off {
    translate: none;
  }

  .mark {
    background-color: transparent;
  }

  /* El subrayado distingue lo propuesto sin depender del color. */
  .done .mark {
    background-color: #ffe08a;
    text-decoration: underline dashed;
    text-underline-offset: 0.2em;
  }

  .mic {
    display: inline-flex;
    padding: 0.3rem;
    border-radius: 50%;
  }

  @media (prefers-reduced-motion: no-preference) {
    .written :is(li, p:not(.dish)) {
      transition:
        opacity 0.3s,
        translate 0.3s;
    }

    .mark {
      transition: background-color 0.5s;
    }

    .mic.on {
      animation: listen 0.9s infinite alternate ease-in-out;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .again-button {
      display: none;
    }
  }

  /* En el móvil las dos cajas caben a la vez en la pantalla, con la frase dictada entera. */
  @media (max-width: 859px) {
    .demo {
      position: relative;
    }

    .said {
      inline-size: 97%;
      padding: 0.35rem 0.8rem 0.8rem;
    }

    blockquote {
      margin-block-start: 0.2rem;
      font-size: 0.9rem;
      line-height: 1.25;
    }

    .written {
      inline-size: 97%;
      padding: 0.75rem 0.9rem 0.45rem;
    }

    .dish {
      margin-block-start: 0;
      font-size: 1.45rem;
    }

    .written {
      container-type: inline-size;
    }

    ul {
      grid-template-columns: repeat(2, minmax(0, auto));
      overflow-wrap: anywhere;
      gap: 0.15rem 0.8rem;
    }

    ul,
    ol {
      margin-block-start: 0.25rem;
      font-size: 1rem;
      line-height: 1.3;
    }

    ol {
      gap: 0.25rem;
    }

    .key {
      margin-block-start: 0.35rem;
      font-size: 0.95rem;
    }

    .more {
      display: none;
    }
  }

  /* Con la letra muy grande no caben dos columnas sin partir las palabras. */
  @container (max-width: 12em) {
    ul {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @keyframes listen {
    from {
      background: transparent;
    }

    to {
      background: rgba(255, 184, 0, 0.35);
    }
  }
</style>
