import { describe, expect, it } from 'vitest';
import {
  dtoFixtures,
  enumFixtures,
  EXPECTED_BINDING_TYPES,
  EXPECTED_BOOK_TEMPLATE_STYLES,
  EXPECTED_DIFFICULTIES,
  EXPECTED_DISH_CATEGORIES,
  EXPECTED_IMPORT_CHOICES,
  EXPECTED_SCALING_MODES,
  EXPECTED_SUBSTITUTION_GOALS,
  EXPECTED_TRIM_SIZES,
  EXPECTED_UNLOCK_WAYS,
} from './contractFixtures.check.js';

function assertExactUnionMembers(
  actual: readonly string[],
  expectedMap: Record<string, true>,
): void {
  expect([...actual].sort()).toEqual(Object.keys(expectedMap).sort());
}

describe('contract fixtures against types.ts', () => {
  it('covers all string-union variants without extra or missing values', () => {
    assertExactUnionMembers(enumFixtures.trimSize, EXPECTED_TRIM_SIZES);
    assertExactUnionMembers(enumFixtures.bindingType, EXPECTED_BINDING_TYPES);
    assertExactUnionMembers(enumFixtures.bookTemplateStyle, EXPECTED_BOOK_TEMPLATE_STYLES);
    assertExactUnionMembers(enumFixtures.difficulty, EXPECTED_DIFFICULTIES);
    assertExactUnionMembers(enumFixtures.dishCategory, EXPECTED_DISH_CATEGORIES);
    assertExactUnionMembers(enumFixtures.scalingMode, EXPECTED_SCALING_MODES);
    assertExactUnionMembers(enumFixtures.substitutionGoal, EXPECTED_SUBSTITUTION_GOALS);
    assertExactUnionMembers(enumFixtures.importChoice, EXPECTED_IMPORT_CHOICES);
    assertExactUnionMembers(enumFixtures.unlockWay, EXPECTED_UNLOCK_WAYS);
  });

  it('uses valid union values inside DTO fixtures', () => {
    expect(dtoFixtures.recipeDocV1.difficulty in EXPECTED_DIFFICULTIES).toBe(true);
    expect(dtoFixtures.recipeDocV1.category in EXPECTED_DISH_CATEGORIES).toBe(true);
    for (const ingredient of dtoFixtures.recipeDocV1.ingredients) {
      expect(ingredient.scaling_mode in EXPECTED_SCALING_MODES).toBe(true);
    }

    expect(dtoFixtures.variantSuggestion.goal in EXPECTED_SUBSTITUTION_GOALS).toBe(true);
    expect(dtoFixtures.bookPreviewState.trim_size in EXPECTED_TRIM_SIZES).toBe(true);
    expect(dtoFixtures.bookPreviewState.binding_type in EXPECTED_BINDING_TYPES).toBe(true);
    expect(dtoFixtures.bookPreviewState.template_style in EXPECTED_BOOK_TEMPLATE_STYLES).toBe(true);
    expect(dtoFixtures.importDecision.choice in EXPECTED_IMPORT_CHOICES).toBe(true);

    expect(dtoFixtures.importSource.map((s) => s.kind)).toEqual(['text', 'cocina_file']);
    expect(dtoFixtures.importConflict.map((c) => c.kind)).toEqual([
      'new',
      'identical',
      'changed',
      'changed',
    ]);
    expect(dtoFixtures.importPreviewOutcome.map((o) => o.status)).toEqual([
      'ready',
      'passphrase_required',
      'wrong_passphrase',
    ]);
  });
});
