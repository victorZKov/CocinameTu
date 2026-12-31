<script lang="ts">
  interface Props {
    open: boolean;
    question: string;
    detail: string;
    yes: string;
    no: string;
    onYes: () => void;
    onNo: () => void;
  }

  let { open, question, detail, yes, no, onYes, onNo }: Props = $props();
  let dialogEl: HTMLDialogElement | undefined = $state();

  $effect(() => {
    if (!dialogEl) return;
    if (open && !dialogEl.open) dialogEl.showModal();
    else if (!open && dialogEl.open) dialogEl.close();
  });
</script>

<dialog bind:this={dialogEl} class="bento-dialog" aria-labelledby="confirm-title" onclose={onNo}>
  <div class="page">
    <h2 id="confirm-title">{question}</h2>
    <p>{detail}</p>
    <button type="button" class="btn-pill btn-neutral main-action" onclick={onNo}>{no}</button>
    <button type="button" class="btn-pill btn-danger main-action" onclick={onYes}>{yes}</button>
  </div>
</dialog>
