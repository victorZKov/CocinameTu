<script lang="ts">
  import { AppShell } from '@recetario/ui-shared';
  import { onInviteLink } from './inviteLinks.js';
  import { TauriIpcBackend } from './tauriBackend.js';

  const backend = new TauriIpcBackend();
  let shell = $state<ReturnType<typeof AppShell>>();

  $effect(() => onInviteLink((link) => shell?.openInvite(link)));
</script>

<AppShell bind:this={shell} {backend} />
