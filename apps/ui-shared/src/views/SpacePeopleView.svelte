<script lang="ts">
  import BackHeader from '../components/BackHeader.svelte';
  import ConfirmDialog from '../components/ConfirmDialog.svelte';
  import Icon from '../components/Icon.svelte';
  import type { SpaceRun } from '../spaceSync.js';
  import type { RecetarioBackend, SpaceMemberView, SpaceView } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    space: SpaceView;
    /** Persona abierta; sin ella, la lista. */
    member: string | undefined;
    busy: boolean;
    run: SpaceRun;
    onOpen: (memberId: string) => void;
    onBack: () => void;
  }

  let { backend, space, member, busy, run, onOpen, onBack }: Props = $props();

  let person = $derived(space.members.find((item) => item.member_id === member));
  let asking = $state<'name' | 'unname' | 'remove' | null>(null);

  function role(item: SpaceMemberView): string {
    return [item.admin ? 'Persona encargada' : '', item.founder ? 'Creó el buzón' : '']
      .filter(Boolean)
      .join(' · ');
  }

  function setAdmin(target: SpaceMemberView, admin: boolean): void {
    asking = null;
    void run(
      'No se ha podido cambiar. Comprueba la conexión a internet.',
      async () => backend.setSpaceAdmin?.(space.space_id, target.member_id, admin),
      admin
        ? `${target.name} ya es persona encargada`
        : `${target.name} ya no es persona encargada`,
    );
  }

  async function remove(target: SpaceMemberView): Promise<void> {
    asking = null;
    const ok = await run(
      'No se ha podido sacar. Comprueba la conexión a internet.',
      async () => backend.removeFromSpace?.(space.space_id, target.member_id),
      `${target.name} ya no está en ${space.name}`,
    );
    if (ok) onBack();
  }

  function ask(question: typeof asking): void {
    if (!busy) asking = question;
  }
</script>

{#snippet face(item: SpaceMemberView)}
  <span class="row-text">
    <strong>{item.name}{item.me ? ' (tú)' : ''}</strong>
    {#if role(item)}<small>{role(item)}</small>{/if}
  </span>
{/snippet}

<div class="page">
  <BackHeader {onBack} />
  {#if member && person}
    {const target = $derived(person)}
    <h1>{target.name}</h1>
    <p class="lead">{role(target) ? `${role(target)}. ` : ''}Está en {space.name}.</p>
    {#if space.admin && !target.me}
      {#if target.admin}
        <button
          type="button"
          class="btn-pill btn-neutral main-action"
          aria-disabled={busy}
          onclick={() => ask('unname')}
        >
          Que deje de ser persona encargada
        </button>
      {:else}
        <p>Una persona encargada puede aceptar, invitar y sacar a gente, y quitar recetas de los demás.</p>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          aria-disabled={busy}
          onclick={() => ask('name')}
        >
          Nombrar persona encargada
        </button>
      {/if}
      <button
        type="button"
        class="btn-pill btn-neutral main-action"
        aria-disabled={busy}
        onclick={() => ask('remove')}
      >
        Sacar del buzón
      </button>
    {/if}

    <ConfirmDialog
      open={asking === 'name'}
      question="¿Nombrar a {target.name} persona encargada?"
      detail="Podrá aceptar, invitar y sacar a gente, y quitar recetas de los demás, igual que tú."
      yes="Sí, nombrar"
      no="Ahora no"
      harmless
      onYes={() => setAdmin(target, true)}
      onNo={() => (asking = null)}
    />
    <ConfirmDialog
      open={asking === 'unname'}
      question="¿Que {target.name} deje de ser persona encargada?"
      detail="Seguirá en el buzón y podrá poner recetas, pero no aceptar ni sacar a gente."
      yes="Sí, que lo deje"
      no="No, dejarlo como está"
      onYes={() => setAdmin(target, false)}
      onNo={() => (asking = null)}
    />
    <ConfirmDialog
      open={asking === 'remove'}
      question="¿Sacar a {target.name} de {space.name}?"
      detail="Dejará de ver las recetas del buzón. Las que puso se quedan, y conserva las copias que guardó. Si quiere volver, tendrá que pedir entrar otra vez."
      yes="Sí, sacar"
      no="No, que se quede"
      onYes={() => void remove(target)}
      onNo={() => (asking = null)}
    />
  {:else}
    <h1>Personas de {space.name}</h1>
    {#if space.admin}
      <p class="lead">Pulsa una persona para nombrarla encargada o sacarla del buzón.</p>
    {:else}
      <p class="lead">
        Las personas encargadas pueden aceptar, invitar y sacar a gente, y quitar recetas.
      </p>
    {/if}
    <ul class="rows">
      {#each space.members as item (item.member_id)}
        <li>
          {#if space.admin && !item.me}
            <button type="button" class="row" onclick={() => onOpen(item.member_id)}>
              {@render face(item)}
              <span class="row-arrow"><Icon name="arrow" size={22} /></span>
            </button>
          {:else}
            <div class="row still">{@render face(item)}</div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  h1,
  strong {
    overflow-wrap: anywhere;
  }

  .still {
    cursor: auto;
  }
</style>
