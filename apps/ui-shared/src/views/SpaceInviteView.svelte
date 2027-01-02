<script lang="ts">
  import { tick } from 'svelte';
  import BackHeader from '../components/BackHeader.svelte';
  import ConfirmDialog from '../components/ConfirmDialog.svelte';
  import type { SpaceRun } from '../spaceSync.js';
  import type { RecetarioBackend, SpaceView } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    space: SpaceView;
    busy: boolean;
    run: SpaceRun;
    onNotify: (message: string) => void;
    onBack: () => void;
  }

  let { backend, space, busy, run, onNotify, onBack }: Props = $props();

  let askNew = $state(false);
  /** Mensaje para copiar a mano, si no se ha podido enviar ni copiar. */
  let byHand = $state('');
  let byHandInput = $state<HTMLTextAreaElement>();

  async function deliver(link: string): Promise<void> {
    const text = `Entra en nuestro buzón de recetas «${space.name}» de CocinameTu. Toca este enlace: ${link}`;
    byHand = '';
    if (backend.shareText) {
      try {
        await backend.shareText(text);
        return;
      } catch {
        // Sin menú para enviar, se copia.
      }
    }
    try {
      await navigator.clipboard.writeText(text);
      onNotify('Invitación copiada. Pégala en un mensaje y envíala.');
    } catch {
      byHand = text;
      await tick();
      byHandInput?.focus();
      byHandInput?.select();
    }
  }

  async function send(): Promise<void> {
    let link: string | undefined;
    const ok = await run(
      'No se ha podido preparar la invitación. Comprueba la conexión a internet.',
      async () => {
        link = await backend.spaceInviteLink?.(space.space_id);
      },
    );
    if (ok && link) await deliver(link);
  }

  function renew(): void {
    askNew = false;
    byHand = '';
    void run(
      'No se ha podido crear otro enlace. Comprueba la conexión a internet.',
      async () => backend.renewSpaceInvite?.(space.space_id),
      'Enlace nuevo creado. El de antes ya no sirve. Envía la invitación otra vez.',
    );
  }
</script>

<div class="page">
  <BackHeader {onBack} />
  <h1>Invitar a alguien a {space.name}</h1>
  <p>
    Envía la invitación por WhatsApp o correo. Quien la abra pedirá entrar, y una persona encargada
    tendrá que aceptarle.
  </p>
  <button
    type="button"
    class="btn-pill btn-primary-tangerine main-action"
    aria-disabled={busy}
    onclick={() => void send()}
  >
    {busy ? 'Un momento…' : 'Enviar la invitación'}
  </button>

  {#if byHand}
    <div class="field">
      <label for="space-invite-text">Copia este mensaje y envíalo</label>
      <textarea bind:this={byHandInput} id="space-invite-text" rows="5" readonly value={byHand}
      ></textarea>
    </div>
  {/if}

  <section class="other" aria-labelledby="new-link-title">
    <h2 id="new-link-title">¿La tiene alguien que no debería?</h2>
    <p class="lead">Crea un enlace nuevo. El de antes deja de servir y quien ya está dentro se queda.</p>
    <button
      type="button"
      class="btn-pill btn-neutral main-action"
      aria-disabled={busy}
      onclick={() => {
        if (!busy) askNew = true;
      }}
    >
      Crear un enlace nuevo
    </button>
  </section>
</div>

<ConfirmDialog
  open={askNew}
  question="¿Crear un enlace nuevo?"
  detail="Las invitaciones que ya has enviado dejarán de servir. Tendrás que enviar otra a quien aún no haya entrado."
  yes="Sí, crear otro"
  no="No, dejar el de ahora"
  onYes={renew}
  onNo={() => (askNew = false)}
/>

<style>
  h1 {
    overflow-wrap: anywhere;
  }

  .other {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
  }
</style>
