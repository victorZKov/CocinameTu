<script lang="ts">
  interface Props {
    /** Confirmación: desaparece sola. */
    message: string | null;
    /** Error: se queda hasta que la persona lo cierra. */
    error: string | null;
    onCloseError: () => void;
  }

  let { message, error, onCloseError }: Props = $props();

  /** Dónde estaba el foco antes de entrar en el aviso, para devolverlo al cerrarlo. */
  let previous: Element | null = null;

  function remember(event: FocusEvent): void {
    previous = event.relatedTarget as Element | null;
  }

  function close(): void {
    onCloseError();
    if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
  }
</script>

<div class="toast-area">
  <!-- Las dos regiones están siempre, para que los lectores anuncien el texto cuando llega. -->
  <div role="status">
    {#if message}<p class="notice">{message}</p>{/if}
  </div>
  <div class={{ notice: error }} onfocusin={remember}>
    <div role="alert">
      {#if error}<p>{error}</p>{/if}
    </div>
    {#if error}
      <button type="button" class="btn-pill btn-neutral" onclick={close}>Cerrar</button>
    {/if}
  </div>
</div>

<style>
  .toast-area {
    position: fixed;
    z-index: 30;
    inset-inline: 1rem;
    inset-block-start: calc(0.75rem + env(safe-area-inset-top, 0px));
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.5rem;
    pointer-events: none;
  }

  .notice {
    box-sizing: border-box;
    max-inline-size: min(100%, 34rem);
    max-block-size: 70dvh;
    overflow-y: auto;
    padding: 0.9rem 1.3rem;
    /* El borde solo se ve con los colores forzados del sistema, donde no hay fondo. */
    border: 2px solid transparent;
    border-radius: var(--radius-md);
    background: var(--text-primary);
    color: #fff;
    font-weight: 700;
    box-shadow: 0 8px 24px rgba(30, 25, 22, 0.3);
    pointer-events: auto;
  }

  div.notice {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    align-items: center;
    gap: 0.6rem 1rem;
  }
</style>
