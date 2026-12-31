<script lang="ts">
  import { AppShell } from '@recetario/ui-shared';
  import { WasmPwaBackend } from './wasmBackend.js';

  const backend = new WasmPwaBackend();
  let shareBanner = $state<string | null>(null);

  $effect(() => {
    void backend.tryAutoOpenUrlShare().then((imported) => {
      if (imported) {
        shareBanner = `Enlace familiar #key descifrado en tu navegador: «${imported.doc.title}»`;
      }
    });
  });
</script>

<AppShell {backend} cookbookName="Recetario Web E2EE" initialShareBanner={shareBanner} />
