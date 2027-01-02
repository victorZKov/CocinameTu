<script lang="ts">
  import Icon from './Icon.svelte';

  /** Etiqueta de un buzón: dibujo, nombre y color. */
  let { name, color }: { name: string; color: number } = $props();
</script>

<span class="mark" data-color={color}>
  <span class="visually-hidden">Buzón</span>
  <span class="drawing"><Icon name="mailbox" size={20} /></span>
  <span class="name">{name}</span>
</span>

<style>
  .mark {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    max-inline-size: 100%;
    padding: 0.2rem min(0.6rem, 12px);
    /* El borde solo se ve con los colores forzados del sistema. */
    border: 1px solid transparent;
    border-radius: 1.2rem;
    background: #e6e1da;
    color: #453b32;
    font-size: 0.88rem;
    font-weight: 700;
    line-height: 1.3;
  }

  .drawing {
    flex: none;
  }

  .name {
    min-inline-size: 0;
    overflow-wrap: anywhere;
    hyphens: auto;
  }

  /* Todas pasan de 7:1. */
  .mark[data-color='0'] {
    background: #d5f0e1;
    color: #0a4f34;
  }

  .mark[data-color='1'] {
    background: #e2defa;
    color: #3a2a8a;
  }

  .mark[data-color='2'] {
    background: #fbe6b8;
    color: #5c3d00;
  }

  .mark[data-color='3'] {
    background: #d6e9f9;
    color: #0d426b;
  }

  .mark[data-color='4'] {
    background: #fbdbe4;
    color: #7c1433;
  }
</style>
