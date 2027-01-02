<script lang="ts">
  import { COMPANY, PrivacyText } from '@recetario/ui-shared';
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';

  interface Props {
    page: 'legal' | 'privacy';
    onGo: (path: string) => void;
  }

  let { page, onGo }: Props = $props();
</script>

<div class="doc">
  <SiteHeader {onGo} />
  <main>
    {#if page === 'privacy'}
      <h1>Privacidad</h1>
      <PrivacyText />
    {:else}
      <h1>Aviso legal</h1>
      <div class="legal-text">
        <h2>Quién está detrás de esta web</h2>
        <dl>
          <dt>Empresa</dt>
          <dd>{COMPANY.name}, constituida en Irlanda</dd>
          <dt>Dirección</dt>
          <dd>{COMPANY.address}</dd>
          <dt>Registro</dt>
          <dd>{COMPANY.register}</dd>
          <dt>Número de IVA</dt>
          <dd>{COMPANY.vat}</dd>
          <dt>Correo</dt>
          <dd><a href="mailto:{COMPANY.email}">{COMPANY.email}</a></dd>
        </dl>
        <p>
          Damos estos datos conforme al S.I. No. 68/2003 de Irlanda (Directiva 2000/31/CE) y al
          artículo 10 de la Ley 34/2002 de España (LSSI-CE).
        </p>

        <h2>Qué ofrecemos</h2>
        <p>
          CocinameTu sirve para guardar recetas, cocinarlas paso a paso, enviarlas y hacer un libro
          con ellas. Es gratis.
        </p>

        <h2>Tus recetas son tuyas</h2>
        <p>
          Lo que escribes y las fotos que añades siguen siendo tuyos. Envía solo recetas y fotos que
          puedas compartir. Si alguien usa un enlace de esta web para algo ilegal, escríbenos y lo
          retiramos.
        </p>

        <h2>Antes de cocinar</h2>
        <p>
          La aplicación lee las fotos y calcula cantidades, tiempos y valores nutricionales de forma
          automática, y puede equivocarse. Repasa la receta antes de empezar. Si tienes alergias o una
          dieta médica, comprueba los ingredientes y consulta a tu médico.
        </p>

        <h2>Haz una copia</h2>
        <p>
          Tus recetas están en tu móvil y nosotros no tenemos copia. Si lo pierdes, no podemos
          recuperarlas. En «Ajustes» puedes guardar una copia.
        </p>

        <h2>El programa</h2>
        <p>
          El código es libre: cualquiera puede usarlo y cambiarlo con las licencias MIT o Apache 2.0.
          El nombre CocinameTu es de {COMPANY.name}.
        </p>

        <h2>Ley aplicable</h2>
        <p>
          Se aplica la ley de Irlanda. Si vives en otro país de la Unión Europea, conservas los
          derechos que te da la ley de tu país como consumidor y puedes acudir a sus juzgados.
        </p>
      </div>
    {/if}
  </main>
  <SiteFooter {onGo} />
</div>

<style>
  .doc {
    max-inline-size: 760px;
    margin-inline: auto;
    padding-inline: 1.1rem;
  }

  h1 {
    margin-block-end: 1rem;
    /* El tope en `vw` solo actúa con la letra ampliada en pantallas estrechas: «Privacidad»
       tiene que caber entera. */
    font-size: min(2em, 13vw);
  }

  /* La columna de las listas no puede ser más ancha que la pantalla. */
  .doc :global(.legal-text ul) {
    grid-template-columns: minmax(0, 1fr);
    padding-inline-start: clamp(1rem, 100vw - 15rem, 1.3rem);
    overflow-wrap: anywhere;
  }

  dl {
    margin: 0;
    display: grid;
    gap: 0.2rem;
  }

  dt {
    font-weight: 700;
  }

  dd {
    margin: 0 0 0.6rem;
  }
</style>
