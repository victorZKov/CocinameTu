<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import SpaceNameField from '../components/SpaceNameField.svelte';
  import { readSenderName } from '../senderName.js';
  import type { SpaceRun } from '../spaceSync.js';
  import type { RecetarioBackend, SpaceInvitePreview, SpaceView } from '../types.js';
  import { userMessage } from '../userMessage.js';

  interface Props {
    backend: RecetarioBackend;
    /** El enlace, o el mensaje entero en el que venía. */
    link: string;
    spaces: SpaceView[];
    busy: boolean;
    run: SpaceRun;
    onOpenSpace: (spaceId: string) => void;
    onBack: () => void;
  }

  let { backend, link, spaces, busy, run, onOpenSpace, onBack }: Props = $props();

  let invite = $state.raw<SpaceInvitePreview | null>(null);
  let error = $state('');
  // svelte-ignore state_referenced_locally
  let myName = $state(spaces.at(-1)?.my_name || readSenderName());
  let nameField = $state<ReturnType<typeof SpaceNameField>>();

  async function load(): Promise<void> {
    error = '';
    try {
      invite = (await backend.previewSpaceInvite?.(link)) ?? null;
      if (!invite) error = 'Esta aplicación no puede abrir invitaciones.';
    } catch (err) {
      error = userMessage(
        err,
        'Comprueba la conexión a internet. Si sigue igual, pide otra invitación a quien te la envió.',
      );
    }
  }

  $effect(() => {
    void load();
  });

  async function join(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy || !(await nameField?.complete())) return;
    let joined: SpaceView | undefined;
    const ok = await run(
      'No se ha podido pedir entrar. Comprueba la conexión a internet.',
      async () => {
        joined = await backend.requestJoinSpace?.(link, myName.trim());
      },
    );
    if (ok && joined) onOpenSpace(joined.space_id);
  }
</script>

{#if error}
  <div class="page">
    <BackHeader {onBack} />
    <h1>No se ha podido abrir la invitación</h1>
    <p role="alert">{error}</p>
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => void load()}
    >
      Probar otra vez
    </button>
    <button type="button" class="btn-pill btn-neutral main-action" onclick={onBack}>Ahora no</button>
  </div>
{:else if !invite}
  <div class="page">
    <BackHeader {onBack} />
    <h1>Tu invitación</h1>
    <p class="lead" role="status">Abriendo la invitación…</p>
  </div>
{:else if invite.status === 'active' || invite.status === 'waiting'}
  {const space = $derived(invite)}
  <div class="page">
    <BackHeader {onBack} />
    <h1>
      {space.status === 'active'
        ? `Ya estás en ${space.space_name}`
        : `Ya has pedido entrar en ${space.space_name}`}
    </h1>
    {#if space.status === 'waiting'}
      <p>Falta que una persona encargada te acepte.</p>
    {/if}
    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => onOpenSpace(space.space_id)}
    >
      Ver el buzón
    </button>
  </div>
{:else if invite.status === 'closed'}
  <div class="page">
    <BackHeader {onBack} />
    <h1>El buzón {invite.space_name} se ha cerrado</h1>
    <p>Ya no se puede entrar. Si quieres compartir recetas, puedes crear otro en «Ajustes», «Buzones».</p>
    <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onBack}>
      Entendido
    </button>
  </div>
{:else}
  <form class="page" novalidate onsubmit={join}>
    <h1>¿Quieres entrar en el buzón {invite.space_name}?</h1>
    <p>Te invita {invite.invited_by}. Verás las recetas de todos y podrás poner las tuyas.</p>
    {#if invite.status === 'rejected'}
      <p class="lead">La otra vez no te aceptaron. Puedes pedirlo de nuevo.</p>
    {/if}
    <SpaceNameField
      bind:this={nameField}
      bind:value={myName}
      id="join-name"
      label="¿Con qué nombre te verán?"
      hint="Pon el nombre por el que te conocen."
      missing="Escribe tu nombre."
    />
    <button type="submit" class="btn-pill btn-primary-tangerine main-action" aria-disabled={busy}>
      {busy ? 'Un momento…' : 'Entrar'}
    </button>
    <button type="button" class="btn-pill btn-neutral main-action" onclick={onBack}>Ahora no</button>
    <p class="lead">
      Una persona encargada del buzón tiene que aceptarte. Verás las recetas en cuanto lo haga.
    </p>
  </form>
{/if}

<style>
  h1,
  p {
    overflow-wrap: anywhere;
  }
</style>
