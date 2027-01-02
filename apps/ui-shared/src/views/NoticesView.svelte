<script lang="ts">
  import { untrack } from 'svelte';
  import BackHeader from '../components/BackHeader.svelte';
  import Icon from '../components/Icon.svelte';
  import JoinRequests from '../components/JoinRequests.svelte';
  import type { SpaceRun } from '../spaceSync.js';
  import { noticeDay, noticeText } from '../spaceWords.js';
  import type { RecetarioBackend, SpaceNotice, SpaceView } from '../types.js';

  interface Props {
    backend: RecetarioBackend;
    spaces: SpaceView[];
    notices: SpaceNotice[];
    busy: boolean;
    run: SpaceRun;
    onSeen: () => void;
    onOpen: (notice: SpaceNotice) => void;
    onBack: () => void;
  }

  let { backend, spaces, notices, busy, run, onSeen, onOpen, onBack }: Props = $props();

  // Las peticiones sin contestar las da cada buzón; aquí van arriba, con sus botones.
  let rest = $derived(notices.filter((notice) => notice.kind !== 'join_request'));
  let waiting = $derived(spaces.some((space) => space.requests.length > 0));

  /** Los que no se habían visto al entrar: se marcan como nuevos hasta salir de la pantalla. */
  let fresh = $state.raw<ReadonlySet<string>>(new Set());

  $effect(() => {
    const unseen = notices.filter((notice) => !notice.seen).map((notice) => notice.id);
    untrack(() => {
      if (unseen.every((id) => fresh.has(id))) return;
      fresh = new Set([...fresh, ...unseen]);
      onSeen();
    });
  });
</script>

{#snippet content(notice: SpaceNotice)}
  <span class="row-text">
    {#if fresh.has(notice.id)}<span class="new">Nuevo</span>{/if}
    <span>{noticeText(notice)}</span>
    <small>{noticeDay(notice.at)}</small>
  </span>
{/snippet}

<div class="page">
  <BackHeader {onBack} />
  <h1>Avisos</h1>

  <JoinRequests {backend} {spaces} {busy} {run} named />

  {#if rest.length > 0}
    <ul class="rows">
      {#each rest as notice (notice.id)}
        <li>
          {#if spaces.some((space) => space.space_id === notice.space_id)}
            <button type="button" class="row" onclick={() => onOpen(notice)}>
              {@render content(notice)}
              <span class="row-arrow"><Icon name="arrow" size={22} /></span>
            </button>
          {:else}
            <div class="row still">{@render content(notice)}</div>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if !waiting}
    <p class="lead">
      No hay avisos. Aquí verás si alguien quiere entrar en tus buzones y las recetas nuevas que pongan.
    </p>
  {/if}
</div>

<style>
  .row-text {
    gap: 0.25rem;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .new {
    align-self: flex-start;
    padding: 0.05rem 0.6rem;
    border-radius: var(--radius-pill);
    background: var(--color-action);
    color: #fff;
    font-size: 0.85rem;
    font-weight: 700;
  }

  .still {
    cursor: auto;
  }
</style>
