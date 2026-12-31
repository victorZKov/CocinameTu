<script lang="ts">
  import type { SubstitutionGoal, VariantSuggestionItem } from '../types.js';

  interface Props {
    selectedGoal: SubstitutionGoal | null;
    suggestions: VariantSuggestionItem[];
    savingVariant?: boolean;
    onSelectGoal: (goal: SubstitutionGoal) => void;
    onSaveVariant: () => void;
  }

  let {
    selectedGoal,
    suggestions,
    savingVariant = false,
    onSelectGoal,
    onSaveVariant,
  }: Props = $props();

  const goals: Array<{ id: SubstitutionGoal; label: string }> = [
    { id: 'lower_fat', label: '🌿 Hacer más ligera' },
    { id: 'gluten_free', label: '🌾 Versión sin gluten' },
    { id: 'vegan', label: '🌱 Versión vegana' },
    { id: 'boost_umami', label: '🍄 Potenciar umami' },
    { id: 'reduce_sugar', label: '🍯 Reducir azúcar' },
  ];
</script>

<section class="bento-card variant-card" aria-labelledby="variant-drawer-title">
  <div>
    <h3 id="variant-drawer-title">Sugerir Variante Culinaria Verificada</h3>
    <p class="variant-sub">
      Calculada con reglas gastronómicas locales. Si te convence, se guarda aparte sin tocar la receta original.
    </p>
  </div>

  <div class="goal-chips">
    {#each goals as g}
      <button
        type="button"
        class="goal-chip"
        aria-pressed={selectedGoal === g.id}
        onclick={() => onSelectGoal(g.id)}
      >
        {g.label}
      </button>
    {/each}
  </div>

  {#if selectedGoal}
    {#if suggestions.length === 0}
      <div class="suggestion-box bento-mint">
        <strong>Esta receta ya cumple de forma natural con ese objetivo culinario.</strong>
      </div>
    {:else}
      <div class="suggestions-list">
        {#each suggestions as s (s.rule_id + s.ingredient_text)}
          <div class="suggestion-box bento-saffron">
            <span class="attrib">{s.attribution_note_es}</span>
            <strong>{s.replacement_text_es}</strong>
            {#if s.technique_note_es}
              <p class="tech-note">Consejo de técnica: {s.technique_note_es}</p>
            {/if}
          </div>
        {/each}

        <button
          type="button"
          class="btn-pill btn-soft-mint"
          disabled={savingVariant}
          onclick={onSaveVariant}
        >
          {savingVariant ? 'Guardando variante...' : 'Guardar como Variante Familiar'}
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

  .variant-card h3 {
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
    background: var(--color-mint);
    border-color: var(--color-mint);
    color: #FFFFFF;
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
