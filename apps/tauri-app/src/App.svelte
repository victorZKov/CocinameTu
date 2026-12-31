<script lang="ts">
  import { AppShell } from '@recetario/ui-shared';
  import { TauriIpcBackend } from './tauriBackend.js';

  const backend = new TauriIpcBackend();
</script>

<AppShell {backend} cookbookName="Recetario Familiar" />
