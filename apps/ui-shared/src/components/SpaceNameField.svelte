<script lang="ts">
  import { tick } from 'svelte';
  import { SPACE_NAME_MAX } from '../spaceWords.js';

  interface Props {
    id: string;
    label: string;
    hint: string;
    /** Qué falta, si se deja en blanco. */
    missing: string;
    value: string;
  }

  let { id, label, hint, missing, value = $bindable() }: Props = $props();

  let input = $state<HTMLInputElement>();
  let blank = $state(false);

  /** Dice si está escrito; si no, lo explica y lleva el foco a la casilla. */
  export async function complete(): Promise<boolean> {
    blank = value.trim() === '';
    if (!blank) return true;
    await tick();
    input?.focus();
    return false;
  }
</script>

<div class="field">
  <label for={id}>{label}</label>
  <input
    bind:this={input}
    {id}
    type="text"
    autocomplete="off"
    maxlength={SPACE_NAME_MAX}
    aria-required="true"
    aria-invalid={blank && value.trim() === ''}
    aria-describedby="{id}-hint {id}-blank"
    bind:value
  />
  <small id="{id}-hint" class="lead">{hint}</small>
  <div id="{id}-blank" role="alert">
    {#if blank && value.trim() === ''}<p class="error-text">{missing}</p>{/if}
  </div>
</div>
