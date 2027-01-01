<script lang="ts">
  import { Icon } from '@recetario/ui-shared';

  // Lo que se dice y lo que la aplicación escribe. Lo comprueba con el motor real
  // crates/heuristic-nlp/tests/web_home_example.rs: si se cambia aquí, hay que cambiarlo allí.
  const said =
    'Pues lleva lentejas, un chorizo, dos zanahorias, una cebolla y una hoja de laurel, para cuatro. Picas la cebolla y la zanahoria, lo pones todo en la olla con agua y lo cueces a fuego lento.'.split(
      ' ',
    );
  const ingredients = [
    { text: '300 g de lentejas', proposed: true },
    { text: '1 chorizo' },
    { text: '2 zanahorias' },
    { text: '1 cebolla' },
    { text: '1 hoja de laurel' },
  ];

  let run = $state(0);
</script>

<div class="demo">
  {#key run}
    <figure class="said">
      <figcaption><Icon name="mic" size={22} /> Tú lo cuentas</figcaption>
      <blockquote>
        {#each said as word, i (i)}<span style:--i={i}>{word}</span>{' '}{/each}
      </blockquote>
    </figure>

    <figure class="written">
      <figcaption>Y queda escrito</figcaption>
      <h3>Lentejas de mamá</h3>
      <p class="people">Para 4 personas</p>
      <ul>
        {#each ingredients as item, i (item.text)}
          <li style:--i={i}>
            <span class={{ mark: item.proposed }}>{item.text}</span>
          </li>
        {/each}
      </ul>
      <ol>
        <li style:--i={5}>Picas la cebolla y la zanahoria.</li>
        <li style:--i={6}>
          Lo pones todo en la olla con agua y lo cueces a fuego lento
          <span class="mark">durante unos 45 minutos</span>.
        </li>
      </ol>
      <p class="key" style:--i={7}>
        <span class="mark">En amarillo</span>, lo que no dijiste. La aplicación te lo propone y tú
        decides.
      </p>
    </figure>
  {/key}
  <button type="button" class="again-button" onclick={() => (run += 1)}>Verlo otra vez</button>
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

  h3 {
    margin-block-start: 0.3rem;
    font-size: 1.9rem;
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
    background: #ffe08a;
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

  .again-button {
    justify-self: end;
    min-block-size: 3rem;
    margin-block-start: 0.7rem;
    padding-inline: 1.2rem;
    border: 0;
    border-radius: var(--radius-pill);
    background: var(--bg-card);
    color: var(--text-primary);
    font-weight: 700;
    cursor: pointer;
  }

  /* Una sola secuencia: se oye la receta palabra a palabra y después se escribe línea a línea. */
  @media (prefers-reduced-motion: no-preference) {
    blockquote span {
      animation: appear 0.25s calc(0.4s + var(--i) * 0.085s) backwards;
    }

    .written li,
    .written .key {
      animation: appear 0.35s calc(1.6s + var(--i) * 0.34s) backwards;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .again-button {
      display: none;
    }
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
