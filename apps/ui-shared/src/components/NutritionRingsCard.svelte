<script lang="ts">
  import type { NutritionPerServingView } from '../types.js';

  interface Props {
    nutrition: NutritionPerServingView | null;
  }

  let { nutrition }: Props = $props();

  const allergenLabels: Record<string, string> = {
    gluten: 'gluten',
    milk: 'leche',
    egg: 'huevo',
    fish: 'pescado',
    crustaceans: 'marisco',
    molluscs: 'moluscos',
    soy: 'soja',
    nuts: 'frutos secos',
    peanuts: 'cacahuetes',
    celery: 'apio',
    mustard: 'mostaza',
    sesame: 'sésamo',
    sulphites: 'sulfitos',
    lupin: 'altramuces',
  };
  const badgeLabels: Record<string, string> = {
    '100 % Sin gluten': 'Sin gluten',
    '100 % Sin lactosa': 'Sin lactosa',
    vegan: 'Vegana',
    vegetarian: 'Vegetariana',
  };

  const RADIUS = 32;
  const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

  function dashOffset(grams: number, refMaxGrams: number): number {
    const ratio = Math.max(0.06, Math.min(1, grams / refMaxGrams));
    return CIRCUMFERENCE * (1 - ratio);
  }
</script>

<section class="bento-card nutrition-bento" aria-labelledby="nutrition-rings-heading">
  <div class="nutri-head">
    <h3 id="nutrition-rings-heading">Valor nutricional por persona</h3>
    {#if nutrition}
      <span class="kcal-pill">{Math.round(nutrition.kcal)} calorías</span>
    {/if}
  </div>

  {#if nutrition}
    <div class="rings-row">
      <div class="ring-cell">
        <svg
          width="84"
          height="84"
          viewBox="0 0 84 84"
          role="img"
          aria-label="Proteína: {nutrition.protein_g.toFixed(1)} gramos por persona"
        >
          <circle cx="42" cy="42" r={RADIUS} stroke="#FFF1F4" stroke-width="8" fill="none" />
          <circle
            cx="42"
            cy="42"
            r={RADIUS}
            stroke="var(--color-berry)"
            stroke-width="8"
            stroke-linecap="round"
            fill="none"
            stroke-dasharray={CIRCUMFERENCE}
            stroke-dashoffset={dashOffset(nutrition.protein_g, 45)}
            transform="rotate(-90 42 42)"
          />
          <text x="42" y="46" text-anchor="middle" class="ring-val">
            {Math.round(nutrition.protein_g)}g
          </text>
        </svg>
        <span class="ring-label">Proteína</span>
      </div>

      <div class="ring-cell">
        <svg
          width="84"
          height="84"
          viewBox="0 0 84 84"
          role="img"
          aria-label="Carbohidratos: {nutrition.carbs_g.toFixed(1)} gramos por persona"
        >
          <circle cx="42" cy="42" r={RADIUS} stroke="#EBF9F3" stroke-width="8" fill="none" />
          <circle
            cx="42"
            cy="42"
            r={RADIUS}
            stroke="var(--color-mint)"
            stroke-width="8"
            stroke-linecap="round"
            fill="none"
            stroke-dasharray={CIRCUMFERENCE}
            stroke-dashoffset={dashOffset(nutrition.carbs_g, 85)}
            transform="rotate(-90 42 42)"
          />
          <text x="42" y="46" text-anchor="middle" class="ring-val">
            {Math.round(nutrition.carbs_g)}g
          </text>
        </svg>
        <span class="ring-label">Hidratos</span>
      </div>

      <div class="ring-cell">
        <svg
          width="84"
          height="84"
          viewBox="0 0 84 84"
          role="img"
          aria-label="Grasas: {nutrition.fat_g.toFixed(1)} gramos por persona"
        >
          <circle cx="42" cy="42" r={RADIUS} stroke="#FFF2EB" stroke-width="8" fill="none" />
          <circle
            cx="42"
            cy="42"
            r={RADIUS}
            stroke="var(--color-tangerine)"
            stroke-width="8"
            stroke-linecap="round"
            fill="none"
            stroke-dasharray={CIRCUMFERENCE}
            stroke-dashoffset={dashOffset(nutrition.fat_g, 45)}
            transform="rotate(-90 42 42)"
          />
          <text x="42" y="46" text-anchor="middle" class="ring-val">
            {Math.round(nutrition.fat_g)}g
          </text>
        </svg>
        <span class="ring-label">Grasas</span>
      </div>
    </div>

    <div class="nutri-footer">
      {#each nutrition.dietary_badges as badge}
        <span class="badge-pill badge-mint">{badgeLabels[badge] ?? badge}</span>
      {/each}
      {#each nutrition.allergens as allergen}
        <span class="badge-pill badge-berry">Contiene {allergenLabels[allergen] ?? allergen}</span>
      {/each}
      <span class="coverage-tag">
        Calculado con el {Math.round(
          nutrition.confidence_coverage <= 1
            ? nutrition.confidence_coverage * 100
            : nutrition.confidence_coverage,
        )} % de los ingredientes
      </span>
    </div>
    <p class="nutri-disclaimer">
      Valores orientativos calculados a partir de tablas de composición (USDA FoodData Central). Ante alergias o intolerancias alimentarias, verifica siempre el etiquetado de cada ingrediente.
    </p>
  {:else}
    <p class="loading-note">Calculando…</p>
  {/if}
</section>

<style>
  .nutrition-bento {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }

  .nutri-head {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 0.5rem;
  }

  .nutri-head h3 {
    font-size: 1.1rem;
  }

  .kcal-pill {
    background: var(--color-tangerine-soft);
    color: var(--color-tangerine-ink);
    border-radius: var(--radius-pill);
    padding: 0.28rem 0.8rem;
    font-family: var(--font-mono);
    font-weight: 800;
    font-size: 0.85rem;
  }

  .rings-row {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 0.65rem;
    justify-items: center;
  }

  .ring-cell {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.35rem;
  }

  .ring-val {
    font-family: var(--font-mono);
    font-size: 0.92rem;
    font-weight: 700;
    fill: var(--text-primary);
  }

  .ring-label {
    font-size: 0.82rem;
    font-weight: 700;
    color: var(--text-secondary);
  }

  .nutri-footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.45rem;
    border-block-start: 1px solid var(--border-subtle);
    padding-block-start: 0.75rem;
  }

  .coverage-tag {
    margin-inline-start: auto;
    font-family: var(--font-mono);
    font-size: 0.76rem;
    color: var(--text-secondary);
  }

  .loading-note {
    font-size: 0.9rem;
    color: var(--text-secondary);
  }

  .nutri-disclaimer {
    margin: 0;
    font-size: 0.75rem;
    line-height: 1.4;
    color: var(--text-secondary);
  }
</style>
