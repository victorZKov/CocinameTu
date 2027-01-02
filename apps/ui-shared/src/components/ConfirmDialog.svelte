<script lang="ts">
  interface Props {
    open: boolean;
    question: string;
    detail: string;
    yes: string;
    no: string;
    onYes: () => void;
    onNo: () => void;
    /** Tercera respuesta, entre las otras dos. */
    also?: { label: string; onPick: () => void };
    /** La respuesta afirmativa no borra ni quita nada. */
    harmless?: boolean;
  }

  let { open, question, detail, yes, no, onYes, onNo, also, harmless = false }: Props = $props();
  let dialogEl: HTMLDialogElement | undefined = $state();
  // Puede haber varias confirmaciones montadas a la vez y cada una necesita sus propios ids.
  const uid = $props.id();

  $effect(() => {
    if (!dialogEl) return;
    if (open && !dialogEl.open) dialogEl.showModal();
    else if (!open && dialogEl.open) dialogEl.close();
  });
</script>

<dialog
  bind:this={dialogEl}
  class="bento-dialog"
  aria-labelledby="{uid}-question"
  aria-describedby="{uid}-detail"
  onclose={onNo}
>
  <div class="page">
    <h2 id="{uid}-question">{question}</h2>
    <p id="{uid}-detail">{detail}</p>
    <button type="button" class="btn-pill btn-neutral main-action" onclick={onNo}>{no}</button>
    {#if also}
      <button type="button" class="btn-pill btn-neutral main-action" onclick={also.onPick}>
        {also.label}
      </button>
    {/if}
    <button
      type="button"
      class={['btn-pill main-action', harmless ? 'btn-primary-tangerine' : 'btn-danger']}
      onclick={onYes}
    >
      {yes}
    </button>
  </div>
</dialog>

<style>
  /* Con la letra muy grande una palabra larga no cabe en el botón: menos relleno y, si aun así no
     cabe, se parte con guion. Con una sola línea el botón se ve igual que los demás. */
  button {
    padding-inline: 8px;
    border-radius: 30px;
    overflow-wrap: anywhere;
  }

  .btn-danger,
  .btn-primary-tangerine {
    hyphens: auto;
  }
</style>
