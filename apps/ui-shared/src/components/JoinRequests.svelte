<script lang="ts">
  import type { SpaceRun } from '../spaceSync.js';
  import type { RecetarioBackend, SpaceRequestView, SpaceView } from '../types.js';
  import ConfirmDialog from './ConfirmDialog.svelte';

  interface Props {
    backend: RecetarioBackend;
    spaces: SpaceView[];
    busy: boolean;
    run: SpaceRun;
    /** Dice también en qué buzón. */
    named?: boolean;
  }

  let { backend, spaces, busy, run, named = false }: Props = $props();

  type Pending = { space: SpaceView; request: SpaceRequestView };

  let pending = $derived<Pending[]>(
    spaces.flatMap((space) => space.requests.map((request) => ({ space, request }))),
  );
  let refusing = $state.raw<Pending | null>(null);

  function accept({ space, request }: Pending): void {
    void run(
      'No se ha podido aceptar. Comprueba la conexión a internet.',
      async () => backend.admitToSpace?.(space.space_id, request.member_id),
      `${request.name} ya está en ${space.name}`,
    );
  }

  function refuse(): void {
    const item = refusing;
    refusing = null;
    if (!item) return;
    void run(
      'No se ha podido contestar. Comprueba la conexión a internet.',
      async () => backend.rejectFromSpace?.(item.space.space_id, item.request.member_id),
      `No has aceptado a ${item.request.name}`,
    );
  }
</script>

{#if pending.length > 0}
  <ul class="requests">
    {#each pending as item (`${item.space.space_id} ${item.request.member_id}`)}
      {const where = $derived(`${item.request.name} en ${item.space.name}`)}
      <li>
        <h2>{item.request.name} quiere entrar{named ? ` en ${item.space.name}` : ''}</h2>
        <p class="lead">Acéptale solo si sabes quién es.</p>
        <button
          type="button"
          class="btn-pill btn-primary-tangerine main-action"
          aria-label="Aceptar a {where}"
          aria-disabled={busy}
          onclick={() => accept(item)}
        >
          Aceptar
        </button>
        <button
          type="button"
          class="btn-pill btn-neutral main-action"
          aria-label="No aceptar a {where}"
          aria-disabled={busy}
          onclick={() => {
            if (!busy) refusing = item;
          }}
        >
          No aceptar
        </button>
      </li>
    {/each}
  </ul>
{/if}

<ConfirmDialog
  open={refusing !== null}
  question="¿No aceptar a {refusing?.request.name ?? ''}?"
  detail="No podrá ver las recetas de {refusing?.space.name ?? ''}. Si cambias de idea, tendrá que pedirlo otra vez."
  yes="No aceptar"
  no="Volver"
  onYes={refuse}
  onNo={() => (refusing = null)}
/>

<style>
  .requests {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.8rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .requests > li {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.7rem;
    padding: 1rem min(1rem, 22px);
    border: 2px solid var(--color-mint-ink);
    border-radius: var(--radius-md);
    background: var(--bg-card);
  }

  h2 {
    overflow-wrap: anywhere;
  }
</style>
