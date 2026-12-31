<script lang="ts">
  import type { WasmPwaBackend } from '../wasmBackend.js';

  interface Props {
    backend: WasmPwaBackend;
    boxId: string;
    pkHashFragment: string;
    onGoHome: () => void;
  }

  let { backend, boxId, pkHashFragment, onGoHome }: Props = $props();

  let authorName = $state('');
  let recipeTitle = $state('');
  let servings = $state('4');
  let dedication = $state('');
  let ingredientsAndSteps = $state('');
  let photoPreviewUrl = $state<string | null>(null);

  let submitting = $state(false);
  let errorMessage = $state<string | null>(null);
  let sealedReceipt = $state<{ title: string; sealedBytes: number; boxId: string } | null>(null);
  let titleInputEl: HTMLInputElement | undefined = $state();

  let cleanPkHash = $derived(pkHashFragment.replace(/^#/, '').trim());

  function handlePhotoSelected(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === 'string') {
        photoPreviewUrl = reader.result;
      }
    };
    reader.readAsDataURL(file);
  }

  async function handleSubmit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    errorMessage = null;

    if (!cleanPkHash) {
      errorMessage =
        'Falta la huella anti-MITM #pk_hash en la URL del buzón. Pide el enlace completo al familiar que creó el libro.';
      return;
    }

    if (!recipeTitle.trim() || !ingredientsAndSteps.trim()) {
      errorMessage = 'Escribe al menos el título del plato, sus ingredientes y los pasos.';
      titleInputEl?.focus();
      return;
    }

    submitting = true;
    try {
      const noteParts: string[] = [];
      if (authorName.trim()) noteParts.push(`Aportada por ${authorName.trim()}`);
      if (dedication.trim()) noteParts.push(dedication.trim());

      const assembled = [
        `${recipeTitle.trim()} (${servings.trim() || '4'} personas)`,
        noteParts.length > 0 ? `Nota: ${noteParts.join(' — ')}` : '',
        ingredientsAndSteps.trim(),
      ]
        .filter(Boolean)
        .join('\n');

      const result = await backend.parseAndSubmitPublicContribution(
        boxId,
        cleanPkHash,
        assembled,
      );
      sealedReceipt = {
        title: result.title,
        sealedBytes: result.sealed_bytes,
        boxId: result.box_id,
      };
    } catch (err) {
      errorMessage =
        err instanceof Error
          ? err.message
          : 'Error al sellar la receta con criptografía post-cuántica X-Wing.';
    } finally {
      submitting = false;
    }
  }
</script>

<div class="mailbox-page">
  <header class="mailbox-topbar">
    <button type="button" class="btn-pill btn-neutral" onclick={onGoHome}>
      ← Portada cocinametu.es
    </button>
    <span class="badge-pill badge-berry">
      🛡 Buzón Post-Cuántico X-Wing (`ML-KEM-768` + verificación `#pk_hash`)
    </span>
  </header>

  <main class="mailbox-main">
    <section class="bento-card bento-saffron intro-banner" aria-labelledby="mailbox-heading">
      <span class="badge-pill badge-tangerine">Buzón Familiar · {boxId}</span>
      <h1 id="mailbox-heading">Envía tu receta para el libro impreso de la familia</h1>
      <p>
        No necesitas instalar ninguna aplicación ni registrarte. Tu receta, foto y dedicatoria se cifran en tu navegador con la clave pública híbrida `X-Wing` verificada mediante `#blake3_256(pubkey)` antes de enviarse.
      </p>
    </section>

    {#if sealedReceipt}
      <section class="bento-card bento-mint receipt-card" role="status" aria-live="polite">
        <h2>¡Receta sellada y enviada al libro familiar!</h2>
        <p>
          <strong>«{sealedReceipt.title}»</strong> se ha encapsulado con `X-Wing` ({sealedReceipt.sealedBytes} bytes opacos) en el buzón <code>{sealedReceipt.boxId}</code>. Solo el dispositivo creador del libro posee la clave privada para abrirla.
        </p>
        <div class="receipt-actions">
          <button
            type="button"
            class="btn-pill btn-primary-tangerine"
            onclick={() => {
              sealedReceipt = null;
              recipeTitle = '';
              dedication = '';
              ingredientsAndSteps = '';
              photoPreviewUrl = null;
            }}
          >
            Enviar otra receta al buzón
          </button>
          <button type="button" class="btn-pill btn-neutral" onclick={onGoHome}>
            Ir a cocinametu.es
          </button>
        </div>
      </section>
    {:else}
      <form
        class="bento-card contribution-form"
        method="POST"
        action="/v1/mailbox/{encodeURIComponent(boxId)}/items"
        aria-labelledby="mailbox-heading"
        onsubmit={(e) => void handleSubmit(e)}
      >
        {#if errorMessage}
          <div class="error-alert bento-berry" role="alert" aria-live="assertive">
            <strong>Revisa el envío:</strong> {errorMessage}
          </div>
        {/if}

        <div class="two-fields">
          <div class="field">
            <label for="contrib-title">Nombre del plato <span aria-hidden="true">*</span></label>
            <input
              bind:this={titleInputEl}
              id="contrib-title"
              name="recipe_title"
              type="text"
              required
              maxlength="140"
              enterkeyhint="next"
              bind:value={recipeTitle}
              placeholder="Ej. Arroz al horno de los domingos"
            />
          </div>

          <div class="field">
            <label for="contrib-author">Tu nombre o parentesco</label>
            <input
              id="contrib-author"
              name="author_name"
              type="text"
              autocomplete="name"
              maxlength="80"
              enterkeyhint="next"
              bind:value={authorName}
              placeholder="Ej. Tía Carmen"
            />
          </div>
        </div>

        <div class="two-fields">
          <div class="field">
            <label for="contrib-servings">Comensales habituales</label>
            <input
              id="contrib-servings"
              name="servings"
              type="text"
              inputmode="numeric"
              pattern="[0-9]+"
              enterkeyhint="next"
              bind:value={servings}
            />
          </div>

          <div class="field">
            <label for="contrib-photo">Fotografía del plato o manuscrito (opcional)</label>
            <input
              id="contrib-photo"
              name="photo"
              type="file"
              accept="image/*"
              onchange={handlePhotoSelected}
            />
          </div>
        </div>

        {#if photoPreviewUrl}
          <div class="photo-preview">
            <img src={photoPreviewUrl} alt="Vista previa de la fotografía seleccionada" />
          </div>
        {/if}

        <div class="field">
          <label for="contrib-dedication">Dedicatoria o truco secreto para el libro</label>
          <input
            id="contrib-dedication"
            name="dedication"
            type="text"
            maxlength="240"
            enterkeyhint="next"
            bind:value={dedication}
            aria-describedby="dedication-hint"
            placeholder="Ej. Dejar reposar 5 minutos tapado con un paño limpio antes de servir."
          />
          <span id="dedication-hint" class="field-hint">
            Aparecerá destacada junto al título en la edición impresa con Typst.
          </span>
        </div>

        <div class="field">
          <label for="contrib-body">
            Ingredientes y pasos de preparación <span aria-hidden="true">*</span>
          </label>
          <textarea
            id="contrib-body"
            name="ingredients_and_steps"
            rows="9"
            required
            bind:value={ingredientsAndSteps}
            aria-describedby="body-hint"
            placeholder={"Ingredientes:\n- 400 g de arroz redondo\n- 2 cucharadas de aceite de oliva virgen extra\n- 1 diente de ajo\n\nPreparación:\n1. Sofreír el ajo 3 minutos.\n2. Hornear 20 minutos a 200 ºC."}
          ></textarea>
          <span id="body-hint" class="field-hint">
            El parser local `heuristic-nlp` estructurará cantidades, tiempos y temperaturas en tu propio navegador sin enviar nada a nubes de IA.
          </span>
        </div>

        <div class="submit-footer">
          <code class="hash-chip">
            Huella anti-MITM: #{cleanPkHash ? cleanPkHash.slice(0, 18) + '…' : 'sin-hash'}
          </code>
          <button
            type="submit"
            class="btn-pill btn-primary-tangerine"
            disabled={submitting}
          >
            {submitting ? 'Cifrando con X-Wing...' : '🔐 Cifrar y enviar al libro familiar'}
          </button>
        </div>
      </form>
    {/if}
  </main>
</div>

<style>
  .mailbox-page {
    max-inline-size: 920px;
    margin-inline: auto;
    padding: clamp(1rem, 2.5vw, 2rem);
    display: flex;
    flex-direction: column;
    gap: 1.25rem;
  }

  .mailbox-topbar {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
  }

  .mailbox-main {
    display: flex;
    flex-direction: column;
    gap: 1.25rem;
  }

  .intro-banner,
  .receipt-card {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.65rem;
    padding: clamp(1.35rem, 2.5vw, 1.85rem);
  }

  h1 {
    font-size: clamp(1.5rem, 2.8vw, 2.1rem);
  }

  .contribution-form {
    display: flex;
    flex-direction: column;
    gap: 1.2rem;
    padding: clamp(1.35rem, 2.5vw, 2rem);
  }

  .error-alert {
    padding: 0.85rem 1rem;
    border-radius: var(--radius-sm);
  }

  .two-fields {
    display: grid;
    grid-template-columns: 1fr;
    gap: 1.15rem;
  }

  @media (min-width: 680px) {
    .two-fields {
      grid-template-columns: 1fr 1fr;
    }
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 0.28rem;
  }

  .field label {
    font-weight: 600;
    font-size: 0.92rem;
  }

  .field input,
  .field textarea {
    font: inherit;
    font-size: max(1rem, 1em);
    min-block-size: 48px;
    padding: 0.7rem 0.85rem;
    border-radius: var(--radius-sm);
    border: 1.5px solid #8A817A;
    background: #FFFFFF;
    color: var(--text-primary);
    box-sizing: border-box;
  }

  .field input:user-invalid,
  .field textarea:user-invalid {
    border-color: #C81E51;
  }

  .field-hint {
    font-size: 0.8rem;
    color: var(--text-secondary);
  }

  .photo-preview {
    max-inline-size: 240px;
    aspect-ratio: 4 / 3;
    border-radius: var(--radius-md);
    overflow: hidden;
    box-shadow: var(--shadow-bento);
  }

  .photo-preview img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: cover;
  }

  .submit-footer,
  .receipt-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.8rem;
  }

  .hash-chip {
    font-size: 0.76rem;
    color: var(--text-secondary);
    background: var(--bg-canvas);
    padding: 0.35rem 0.65rem;
    border-radius: var(--radius-sm);
  }
</style>
