<script lang="ts">
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';

  let { onGo }: { onGo: (path: string) => void } = $props();
</script>

<div class="note">
  <SiteHeader {onGo} />
  <main class="page">
    <h1>Esta invitación no se puede usar</h1>
    <p>
      Todavía no se pueden mandar recetas al libro de otra persona desde aquí. Escribe la receta en
      CocinameTu y envíasela por WhatsApp o por correo.
    </p>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => onGo('/app')}
    >
      Escribir la receta
    </button>
  </main>
  <SiteFooter {onGo} />
</div>

<style>
  .note {
    max-inline-size: 640px;
    margin-inline: auto;
    padding-inline: 1.1rem;
  }
</style>
