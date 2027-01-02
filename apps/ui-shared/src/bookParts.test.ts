import { describe, expect, it } from 'vitest';
import {
  addPart,
  chosenChapters,
  movePartUp,
  OTHER_RECIPES,
  putInPart,
  removePart,
  renamePart,
  setIncluded,
  takeOutOfPart,
  updateSelection,
} from './bookParts.js';

const soups = { title: 'De cuchara', subtitle: 'Caldos', recipe_ids: ['lentejas', 'caldo'] };
const sweets = { title: 'Postres', subtitle: 'Dulces', recipe_ids: ['arroz'] };
const start = updateSelection({ parts: [], left_out: [] }, [soups, sweets]);
const soupsId = start.parts[0]!.id;
const sweetsId = start.parts[1]!.id;
const titles = (selection: typeof start) => chosenChapters(selection).map((c) => c.title);

describe('book selection', () => {
  it('starts with every recipe in the parts proposed by the engine', () => {
    expect(chosenChapters(start)).toEqual([soups, sweets]);
  });

  it('leaves out the recipes that are not wanted and the parts that end up empty', () => {
    const chosen = setIncluded(start, ['arroz', 'caldo'], false);
    expect(chosenChapters(chosen)).toEqual([{ ...soups, recipe_ids: ['lentejas'] }]);
    expect(chosenChapters(setIncluded(chosen, ['arroz', 'caldo'], true))).toEqual([soups, sweets]);
  });

  it('keeps each recipe in one part only', () => {
    const own = putInPart(addPart(start, 'x', 'De domingo'), 'lentejas', 'x');
    expect(chosenChapters(own).map((c) => c.recipe_ids)).toEqual([['caldo'], ['arroz'], ['lentejas']]);
  });

  it('moves recipes to «Otras recetas» when they leave a part or the part is removed', () => {
    const out = takeOutOfPart(start, 'lentejas');
    expect(chosenChapters(out).at(-1)).toEqual({
      title: OTHER_RECIPES,
      subtitle: null,
      recipe_ids: ['lentejas'],
    });
    const removed = removePart(out, soupsId);
    expect(titles(removed)).toEqual(['Postres', OTHER_RECIPES]);
    expect(chosenChapters(removed).at(-1)!.recipe_ids).toEqual(['lentejas', 'caldo']);
  });

  it('never removes «Otras recetas» while it has recipes', () => {
    const out = takeOutOfPart(start, 'lentejas');
    expect(removePart(out, out.parts.at(-1)!.id)).toEqual(out);
  });

  it('removes an empty part without creating another one', () => {
    expect(removePart(addPart(start, 'x', 'Nuevo'), 'x').parts).toEqual(start.parts);
  });

  it('renames a part, drops the proposed line under it and never leaves it without a name', () => {
    expect(chosenChapters(renamePart(start, sweetsId, ' Meriendas '))[1]).toEqual({
      title: 'Meriendas',
      subtitle: null,
      recipe_ids: ['arroz'],
    });
    expect(renamePart(start, sweetsId, '  ').parts).toEqual(start.parts);
  });

  it('changes the order', () => {
    expect(titles(movePartUp(start, 1))).toEqual(['Postres', 'De cuchara']);
    expect(titles(movePartUp(start, 0))).toEqual(['De cuchara', 'Postres']);
  });

  it('keeps what was prepared when recipes are added or deleted later', () => {
    const prepared = setIncluded(renamePart(start, soupsId, 'De la abuela'), ['arroz'], false);
    const later = updateSelection(prepared, [
      { ...soups, recipe_ids: ['lentejas', 'cocido'] },
      { ...sweets, recipe_ids: [] },
    ]);
    expect(chosenChapters(later)).toEqual([
      { title: 'De la abuela', subtitle: null, recipe_ids: ['lentejas', 'cocido'] },
    ]);
    expect(later.left_out).toEqual([]);
  });
});
