<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import Icon from '../components/Icon.svelte';
  import SpaceMark from '../components/SpaceMark.svelte';
  import SpaceNameField from '../components/SpaceNameField.svelte';
  import { readSenderName } from '../senderName.js';
  import type { SpaceRun, SpaceSyncState } from '../spaceSync.js';
  import { statusLine } from '../spaceWords.js';
  import type { AppView, RecetarioBackend, SpaceView } from '../types.js';

  type Panel = Extract<AppView, { name: 'spaces' }>['panel'];

  interface Props {
    backend: RecetarioBackend;
    spaces: SpaceView[];
    panel: Panel;
    busy: boolean;
    sync: SpaceSyncState;
    run: SpaceRun;
    onGo: (panel: Panel) => void;
    onOpen: (spaceId: string) => void;
    onCreated: (spaceId: string) => void;
    onInvite: (text: string) => void;
    onBack: () => void;
  }

  let { backend, spaces, panel, busy, sync, run, onGo, onOpen, onCreated, onInvite, onBack }: Props =
    $props();

  let name = $state('');
  // Se propone el último nombre usado. Al crear cambia la lista, y lo escrito no se toca.
  // svelte-ignore state_referenced_locally
  let myName = $state(spaces.at(-1)?.my_name || readSenderName());
  let invite = $state('');
  let inviteBlank = $state(false);
  let inviteInput = $state<HTMLTextAreaElement>();
  let nameField = $state<ReturnType<typeof SpaceNameField>>();
  let myNameField = $state<ReturnType<typeof SpaceNameField>>();

  async function create(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy || !(await nameField?.complete()) || !(await myNameField?.complete())) return;
    let created: SpaceView | undefined;
    const ok = await run(
      'No se ha podido crear el buzón. Comprueba la conexión a internet.',
      async () => {
        created = await backend.createSpace?.(name.trim(), myName.trim());
      },
      'Buzón creado. Ya puedes invitar a alguien.',
    );
    if (ok && created) onCreated(created.space_id);
  }

  function openInvite(event: SubmitEvent): void {
    event.preventDefault();
    inviteBlank = invite.trim() === '';
    if (inviteBlank) inviteInput?.focus();
    else onInvite(invite.trim());
  }

  function asking(space: SpaceView): string {
    const count = space.requests.length;
    return count === 1 ? '1 persona quiere entrar' : `${count} personas quieren entrar`;
  }
</script>

{#if panel === 'create'}
  <form class="page" novalidate onsubmit={create}>
    <BackHeader {onBack} />
    <h1>Crear un buzón</h1>
    <SpaceNameField
      bind:this={nameField}
      bind:value={name}
      id="space-name"
      label="¿Cómo se llama el buzón?"
      hint="Por ejemplo: «Familia García»."
      missing="Escribe un nombre para el buzón."
    />
    <SpaceNameField
      bind:this={myNameField}
      bind:value={myName}
      id="space-my-name"
      label="¿Con qué nombre te verán los demás?"
      hint="Saldrá al lado de las recetas que pongas."
      missing="Escribe tu nombre."
    />
    <button
      type="submit"
      class="btn-pill btn-primary-tangerine main-action"
      aria-disabled={busy}
    >
      {busy ? 'Creando…' : 'Crear el buzón'}
    </button>
  </form>
{:else if panel === 'paste'}
  <form class="page" novalidate onsubmit={openInvite}>
    <BackHeader {onBack} />
    <h1>Tengo una invitación</h1>
    <p>
      Copia el mensaje que te han enviado y pégalo aquí. Puedes pegarlo entero.
    </p>
    <div class="field">
      <label for="space-invite">Mensaje o enlace de la invitación</label>
      <textarea
        bind:this={inviteInput}
        id="space-invite"
        rows="4"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        aria-invalid={inviteBlank && invite.trim() === ''}
        aria-describedby="space-invite-blank"
        bind:value={invite}
      ></textarea>
      <div id="space-invite-blank" role="alert">
        {#if inviteBlank && invite.trim() === ''}
          <p class="error-text">Pega aquí el mensaje de la invitación.</p>
        {/if}
      </div>
    </div>
    <button type="submit" class="btn-pill btn-primary-tangerine main-action">Seguir</button>
  </form>
{:else}
  <div class="page">
    <BackHeader {onBack} />
    <h1>Buzones</h1>
    <p class="lead">
      Un buzón es un sitio para compartir recetas con tu familia o tus amigos. Todos ven las recetas
      y todos pueden poner las suyas.
    </p>

    {#if spaces.length > 0}
      <ul class="rows">
        {#each spaces as space (space.space_id)}
          <li>
            <button type="button" class="row" onclick={() => onOpen(space.space_id)}>
              <span class="row-text">
                <span><SpaceMark name={space.name} color={space.color} /></span>
                <span>{statusLine(space)}</span>
                {#if space.requests.length > 0}<strong class="asking">{asking(space)}</strong>{/if}
              </span>
              <span class="row-arrow"><Icon name="arrow" size={22} /></span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    <button
      type="button"
      class="btn-pill btn-primary-tangerine main-action"
      onclick={() => onGo('create')}
    >
      Crear un buzón
    </button>
    <button type="button" class="btn-pill btn-neutral main-action" onclick={() => onGo('paste')}>
      Tengo una invitación
    </button>

    <p class={['lead', { 'visually-hidden': sync === 'ok' }]} role="status">
      {#if sync === 'offline'}
        Ahora no hay internet. Lo nuevo aparecerá cuando vuelva.
      {:else if sync === 'failed'}
        No se ha podido mirar si hay algo nuevo. Se volverá a mirar más tarde.
      {/if}
    </p>
  </div>
{/if}

<style>
  .row-text {
    gap: 0.3rem;
  }

  .asking {
    color: var(--color-action);
  }
</style>
