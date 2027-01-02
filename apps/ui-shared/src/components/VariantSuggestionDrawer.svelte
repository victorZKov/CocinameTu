<script lang="ts">
  import type { SubstitutionGoal, VariantSuggestionItem } from '../types.js';

  interface Props {
    selectedGoal: SubstitutionGoal | null;
    /** Opción a la que corresponden las sugerencias; `null` mientras no hay respuesta. */
    answeredGoal?: SubstitutionGoal | null;
    suggestions: VariantSuggestionItem[];
    savingVariant?: boolean;
    onSelectGoal: (goal: SubstitutionGoal) => void;
    onSaveVariant: () => void;
  }

  let {
    selectedGoal,
    answeredGoal = null,
    suggestions,
    savingVariant = false,
    onSelectGoal,
    onSaveVariant,
  }: Props = $props();

  const goals: Array<{ id: SubstitutionGoal; emoji: string; label: string }> = [
    { id: 'lower_fat', emoji: '🌿', label: 'Con menos grasa' },
    { id: 'gluten_free', emoji: '🌾', label: 'Sin gluten' },
    { id: 'vegan', emoji: '🌱', label: 'Sin nada de origen animal' },
    { id: 'boost_umami', emoji: '🍄', label: 'Con más sabor' },
    { id: 'reduce_sugar', emoji: '🍯', label: 'Con menos azúcar' },
  ];

  let answered = $derived(selectedGoal !== null && answeredGoal === selectedGoal);
  let summary = $derived.by(() => {
    if (!answered) return '';
    const name = goals.find((g) => g.id === selectedGoal)?.label;
    const count = suggestions.length;
    if (count === 0) return `${name}: no hemos encontrado ningún cambio`;
    return `${name}: ${count} ${count === 1 ? 'cambio propuesto' : 'cambios propuestos'}`;
  });
</script>

<section class="bento-card variant-card" aria-labelledby="variant-drawer-title">
  <div>
    <h2 id="variant-drawer-title">¿Quieres cambiar algo de esta receta?</h2>
    <p class="variant-sub">
      Elige una opción y te diremos qué ingredientes cambiar. Tu receta original no se toca.
    </p>
  </div>

  <div class="goal-chips">
    {#each goals as g}
      <button
        type="button"
        class="goal-chip"
        aria-pressed={selectedGoal === g.id}
        aria-disabled={savingVariant}
        onclick={() => !savingVariant && onSelectGoal(g.id)}
      >
        <span aria-hidden="true">{g.emoji}</span>
        {g.label}
      </button>
    {/each}
  </div>

  <p class="visually-hidden" role="status">{savingVariant ? 'Guardando…' : summary}</p>

  {#if answered}
    {#if suggestions.length === 0}
      <div class="suggestion-box bento-mint">
        <strong>No hemos encontrado ningún cambio para esta receta.</strong>
      </div>
    {:else}
      <div class="suggestions-list">
        {#each suggestions as s (s.rule_id + s.ingredient_text)}
          <div class="suggestion-box bento-saffron">
            <span class="attrib">{s.attribution_note_es}</span>
            <strong>{s.replacement_text_es}</strong>
            {#if s.technique_note_es}
              <p class="tech-note">Consejo: {s.technique_note_es}</p>
            {/if}
          </div>
        {/each}

        <button
          type="button"
          class="btn-pill btn-soft-mint"
          aria-disabled={savingVariant}
          onclick={() => !savingVariant && onSaveVariant()}
        >
          {savingVariant ? 'Guardando…' : 'Guardar como receta nueva'}
        </button>
      </div>
    {/if}
  {/if}
</section>

<style>
  .variant-card {
    display: flex;
    flex-direction: column;
    gap: 0.9rem;
  }

  .variant-card h2 {
    font-size: 1.08rem;
  }

  .variant-sub {
    font-size: 0.85rem;
    color: var(--text-secondary);
    margin-block-start: 0.2rem;
  }

  .goal-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .goal-chip {
    border: 1.5px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--bg-canvas);
    color: var(--text-primary);
    padding: 0.45rem 0.9rem;
    font-size: 0.86rem;
    font-weight: 700;
    cursor: pointer;
  }

  .goal-chip[aria-pressed='true'] {
    background: var(--color-mint-ink);
    border-color: var(--color-mint-ink);
    color: #FFFFFF;
  }

  .goal-chip[aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .suggestions-list {
    display: flex;
    flex-direction: column;
    gap: 0.7rem;
  }

  .suggestion-box {
    border-radius: var(--radius-md);
    padding: 0.9rem 1rem;
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }

  .attrib {
    font-size: 0.78rem;
    font-weight: 800;
    color: var(--color-saffron-ink);
  }

  .tech-note {
    font-size: 0.84rem;
    color: var(--text-secondary);
  }
</style>
