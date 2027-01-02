<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import ConfirmDialog from '../components/ConfirmDialog.svelte';
  import Icon from '../components/Icon.svelte';
  import JoinRequests from '../components/JoinRequests.svelte';
  import SpaceNameField from '../components/SpaceNameField.svelte';
  import type { SpaceRun } from '../spaceSync.js';
  import { adminNames, howManyPeople, howManyRecipes, peopleNames } from '../spaceWords.js';
  import type { AppView, RecetarioBackend, SpaceStatus, SpaceView } from '../types.js';

  type Panel = Extract<AppView, { name: 'space' }>['panel'];

  interface Props {
    backend: RecetarioBackend;
    space: SpaceView;
    panel: Panel;
    busy: boolean;
    run: SpaceRun;
    onGo: (panel: Panel) => void;
    onSeeRecipes: () => void;
    onPaste: () => void;
    onBack: () => void;
  }

  let { backend, space, panel, busy, run, onGo, onSeeRecipes, onPaste, onBack }: Props = $props();

  let asking = $state<'leave' | 'name-other' | 'close' | 'cancel' | null>(null);
  // La casilla empieza con el nombre de ahora; lo escrito no cambia si llega algo nuevo.
  // svelte-ignore state_referenced_locally
  let name = $state(space.name);
  let nameField = $state<ReturnType<typeof SpaceNameField>>();

  const ended: Record<Exclude<SpaceStatus, 'active' | 'waiting'>, { title: string; text: string }> = {
    rejected: {
      title: 'No te han aceptado',
      text: 'Si crees que es un error, habla con quien te invitó y pide entrar otra vez con su invitación.',
    },
    left: {
      title: 'Has salido de este buzón',
      text: 'Ya no ves sus recetas. Conservas las tuyas y las que guardaste. Para volver, pide otra invitación.',
    },
    removed: {
      title: 'Te han sacado de este buzón',
      text: 'Ya no ves sus recetas. Conservas las tuyas y las que guardaste. Si crees que es un error, habla con una persona encargada.',
    },
    closed: {
      title: 'Este buzón se ha cerrado',
      text: 'Ya no hay recetas en él. Conservas las tuyas y las que guardaste.',
    },
  };

  let alone = $derived(space.members.length <= 1);
  let admins = $derived(adminNames(space));

  function askLeave(): void {
    if (!busy) asking = space.last_admin && !alone ? 'name-other' : 'leave';
  }

  function leave(): void {
    asking = null;
    void run(
      'No se ha podido salir. Comprueba la conexión a internet.',
      async () => backend.leaveSpace?.(space.space_id),
      `Has salido de ${space.name}`,
    );
  }

  function close(): void {
    asking = null;
    void run(
      'No se ha podido cerrar. Comprueba la conexión a internet.',
      async () => backend.closeSpace?.(space.space_id),
      `El buzón ${space.name} se ha cerrado`,
    );
  }

  async function cancel(): Promise<void> {
    asking = null;
    const ok = await run(
      'No se ha podido retirar. Comprueba la conexión a internet.',
      async () => backend.cancelJoinSpace?.(space.space_id),
      'Ya no has pedido entrar',
    );
    if (ok) onBack();
  }

  async function forget(): Promise<void> {
    const ok = await run(
      'No se ha podido quitar de la lista.',
      async () => backend.forgetSpace?.(space.space_id),
      'Quitado de la lista',
    );
    if (ok) onBack();
  }

  async function rename(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy || !(await nameField?.complete())) return;
    const ok = await run(
      'No se ha podido cambiar el nombre. Comprueba la conexión a internet.',
      async () => backend.renameSpace?.(space.space_id, name.trim()),
      'Nombre cambiado',
    );
    if (ok) onBack();
  }

  function setMuted(event: Event): void {
    const box = event.currentTarget as HTMLInputElement;
    const muted = !box.checked;
    void run(
      'No se ha podido guardar.',
      async () => backend.muteSpace?.(space.space_id, muted),
      muted ? 'No se te avisará de las recetas nuevas' : 'Se te avisará de las recetas nuevas',
    ).then(() => (box.checked = !space.muted));
  }
</script>

{#if panel === 'rename' && space.status === 'active'}
  <form class="page" novalidate onsubmit={rename}>
    <BackHeader {onBack} />
    <h1>Cambiar el nombre</h1>
    <SpaceNameField
      bind:this={nameField}
      bind:value={name}
      id="space-rename"
      label="Nombre del buzón"
      hint="Cambia para todas las personas del buzón."
      missing="Escribe un nombre para el buzón."
    />
    <button type="submit" class="btn-pill btn-primary-tangerine main-action" aria-disabled={busy}>
      {busy ? 'Guardando…' : 'Guardar el nombre'}
    </button>
  </form>
{:else}
  <div class="page">
    <BackHeader {onBack} />

    {#if space.status === 'active'}
      <h1>{space.name}</h1>

      <JoinRequests {backend} spaces={[space]} {busy} {run} />

      {#if space.unsent_changes > 0}
        <p class="lead">
          {space.unsent_changes === 1
            ? 'Queda 1 cambio tuyo por enviar. Se enviará solo cuando haya internet.'
            : `Quedan ${space.unsent_changes} cambios tuyos por enviar. Se enviarán solos cuando haya internet.`}
        </p>
      {/if}

      <ul class="rows">
        <li>
          <button type="button" class="row" onclick={onSeeRecipes}>
            <span class="row-icon"><Icon name="recipes" /></span>
            <span class="row-text">
              <strong>{howManyRecipes(space.recipe_count)}</strong>
              <small>Ver las recetas</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
        <li>
          <button type="button" class="row" onclick={() => onGo('people')}>
            <span class="row-icon"><Icon name="people" /></span>
            <span class="row-text">
              <strong>{howManyPeople(space.members.length)}</strong>
              <small>{peopleNames(space.members)}</small>
            </span>
            <span class="row-arrow"><Icon name="arrow" size={22} /></span>
          </button>
        </li>
      </ul>

      {#if space.admin}
        <button
          type="button"
          class={[
            'btn-pill main-action',
            space.requests.length > 0 ? 'btn-neutral' : 'btn-primary-tangerine',
          ]}
          onclick={() => onGo('invite')}
        >
          Invitar a alguien
        </button>
      {/if}
      <button
        type="button"
        class={['btn-pill main-action', space.admin ? 'btn-neutral' : 'btn-primary-tangerine']}
        onclick={() => onGo('add')}
      >
        Poner una receta
      </button>
      {#if !space.admin && admins}
        <p class="lead">Para que entre alguien más, pídeselo a {admins}.</p>
      {/if}

      <ul class="rows">
        <li>
          <label class="row">
            <input type="checkbox" checked={!space.muted} onchange={setMuted} />
            <span class="row-text">
              <strong>Avisarme de las recetas nuevas</strong>
              <small>Salen en «Avisos», en Inicio</small>
            </span>
          </label>
        </li>
        {#if space.admin}
          <li>
            <button type="button" class="row" onclick={() => onGo('rename')}>
              <span class="row-icon"><Icon name="write" /></span>
              <span class="row-text"><strong>Cambiar el nombre</strong></span>
              <span class="row-arrow"><Icon name="arrow" size={22} /></span>
            </button>
          </li>
        {/if}
      </ul>

      <button type="button" class="btn-pill btn-neutral main-action" aria-disabled={busy} onclick={askLeave}>
        Salir del buzón
      </button>
      {#if space.can_close}
        <button
          type="button"
          class="btn-pill btn-neutral main-action"
          aria-disabled={busy}
          onclick={() => {
            if (!busy) asking = 'close';
          }}
        >
          Cerrar el buzón para todos
        </button>
      {/if}
    {:else if space.status === 'waiting'}
      <h1>Esperando a que te acepten</h1>
      <p>
        Has pedido entrar en <strong>{space.name}</strong> con el nombre <strong>{space.my_name}</strong>.
      </p>
      <p>
        Una persona encargada del buzón tiene que aceptarte. Cuando lo haga, lo verás en «Avisos» y las
        recetas saldrán con las tuyas.
      </p>
      <p class="lead">Puedes salir de aquí y seguir usando la aplicación.</p>
      <button
        type="button"
        class="btn-pill btn-neutral main-action"
        aria-disabled={busy}
        onclick={() => {
          if (!busy) asking = 'cancel';
        }}
      >
        Ya no quiero entrar
      </button>
    {:else}
      <h1>{ended[space.status].title}</h1>
      <p><strong>{space.name}</strong></p>
      <p>{ended[space.status].text}</p>
      {#if space.status !== 'closed'}
        <button type="button" class="btn-pill btn-primary-tangerine main-action" onclick={onPaste}>
          Tengo una invitación
        </button>
      {/if}
      <button
        type="button"
        class="btn-pill btn-neutral main-action"
        aria-disabled={busy}
        onclick={() => void forget()}
      >
        Quitar de la lista
      </button>
    {/if}
  </div>
{/if}

<ConfirmDialog
  open={asking === 'leave'}
  question="¿Salir de {space.name}?"
  detail={alone
    ? 'Eres la única persona que queda, así que el buzón se cerrará. Conservas tus recetas y las que guardaste.'
    : 'Dejarás de ver las recetas de los demás. Las que pusiste se quedan en el buzón. Conservas tus recetas y las que guardaste. Para volver tendrán que aceptarte otra vez.'}
  yes="Sí, salir"
  no="No, quedarme"
  onYes={leave}
  onNo={() => (asking = null)}
/>

<ConfirmDialog
  open={asking === 'name-other'}
  question="Antes de salir, nombra a otra persona encargada"
  detail="Ahora solo lo eres tú. Sin nadie encargado no se podría aceptar a gente nueva. Elige a una persona, nómbrala y después podrás salir."
  yes="Elegir a una persona"
  no="Ahora no"
  harmless
  onYes={() => {
    asking = null;
    onGo('people');
  }}
  onNo={() => (asking = null)}
/>

<ConfirmDialog
  open={asking === 'close'}
  question="¿Cerrar {space.name} para todos?"
  detail="El buzón desaparecerá para todas las personas y nadie verá ya sus recetas. Cada uno conserva las suyas y las que guardó. No se puede deshacer."
  yes="Sí, cerrarlo"
  no="No, dejarlo"
  onYes={close}
  onNo={() => (asking = null)}
/>

<ConfirmDialog
  open={asking === 'cancel'}
  question="¿Ya no quieres entrar en {space.name}?"
  detail="Se retira lo que has pedido. Si cambias de idea, abre otra vez la invitación."
  yes="Ya no quiero"
  no="Seguir esperando"
  onYes={() => void cancel()}
  onNo={() => (asking = null)}
/>

<style>
  h1,
  p {
    overflow-wrap: anywhere;
  }

  label.row {
    cursor: pointer;
  }

  label.row input {
    flex: none;
    inline-size: min(1.6rem, 40px);
    block-size: min(1.6rem, 40px);
    accent-color: var(--color-action);
  }
</style>
