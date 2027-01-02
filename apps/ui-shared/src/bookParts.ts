import type { BookChapterView } from './types.js';

/** Apartado del libro tal como lo prepara la persona. Puede estar vacío mientras lo prepara. */
export interface BookPart {
  id: string;
  title: string;
  subtitle: string | null;
  recipe_ids: string[];
}

export interface BookSelection {
  parts: BookPart[];
  /** Recetas que no van en el libro. Siguen en su apartado por si se vuelven a poner. */
  left_out: string[];
}

/** Aquí van las recetas que se sacan de un apartado, para que ninguna desaparezca del libro. */
export const OTHER_RECIPES = 'Otras recetas';
const OTHER_ID = 'otras';

const emptySelection: BookSelection = { parts: [], left_out: [] };
let remembered: BookSelection = emptySelection;

/** Lo preparado se conserva al ir a otra pantalla. Se pierde al cerrar la aplicación. */
export function rememberedSelection(): BookSelection {
  return remembered;
}

export function rememberSelection(selection: BookSelection): void {
  remembered = selection;
}

/**
 * Pone al día lo preparado con las recetas que hay ahora: quita las borradas y añade las nuevas en
 * el apartado que propone el motor.
 */
export function updateSelection(
  selection: BookSelection,
  proposed: BookChapterView[],
): BookSelection {
  const existing = new Set(proposed.flatMap((chapter) => chapter.recipe_ids));
  const placed = new Set(selection.parts.flatMap((part) => part.recipe_ids));
  const parts = selection.parts.map((part) => ({
    ...part,
    recipe_ids: part.recipe_ids.filter((id) => existing.has(id)),
  }));
  for (const chapter of proposed) {
    const fresh = chapter.recipe_ids.filter((id) => !placed.has(id));
    if (fresh.length === 0) continue;
    const id = `motor:${chapter.title}`;
    const part = parts.find((candidate) => candidate.id === id);
    if (part) part.recipe_ids.push(...fresh);
    else parts.push({ id, title: chapter.title, subtitle: chapter.subtitle, recipe_ids: fresh });
  }
  return { parts, left_out: selection.left_out.filter((id) => existing.has(id)) };
}

/** Recetas de un apartado que sí van en el libro. */
export function includedIn(selection: BookSelection, part: BookPart): string[] {
  return part.recipe_ids.filter((id) => !selection.left_out.includes(id));
}

/** Lo que se manda a hacer: los apartados con recetas, en su orden. */
export function chosenChapters(selection: BookSelection): BookChapterView[] {
  return selection.parts
    .map((part) => ({
      title: part.title,
      subtitle: part.subtitle,
      recipe_ids: includedIn(selection, part),
    }))
    .filter((chapter) => chapter.recipe_ids.length > 0);
}

export function setIncluded(
  selection: BookSelection,
  ids: string[],
  included: boolean,
): BookSelection {
  const others = selection.left_out.filter((id) => !ids.includes(id));
  return { ...selection, left_out: included ? others : [...others, ...ids] };
}

export function addPart(selection: BookSelection, id: string, title: string): BookSelection {
  return {
    ...selection,
    parts: [...selection.parts, { id, title, subtitle: null, recipe_ids: [] }],
  };
}

/** Sin nombre no cambia nada: un apartado siempre tiene título en el libro. */
export function renamePart(selection: BookSelection, id: string, title: string): BookSelection {
  const name = title.trim();
  return {
    ...selection,
    parts: selection.parts.map((part) =>
      part.id === id && name && name !== part.title
        ? // La frase de debajo la propone el motor para el título anterior.
          { ...part, title: name, subtitle: null }
        : part,
    ),
  };
}

export function movePartUp(selection: BookSelection, position: number): BookSelection {
  const parts = [...selection.parts];
  const [moved] = parts.splice(position, 1);
  if (!moved || position < 1) return selection;
  parts.splice(position - 1, 0, moved);
  return { ...selection, parts };
}

/** Cada receta está en un solo apartado: ponerla en uno la saca del que estaba. */
export function putInPart(selection: BookSelection, recipe: string, id: string): BookSelection {
  return {
    ...selection,
    parts: selection.parts.map((part) => {
      const rest = part.recipe_ids.filter((candidate) => candidate !== recipe);
      if (part.id === id) {
        return part.recipe_ids.includes(recipe) ? part : { ...part, recipe_ids: [...rest, recipe] };
      }
      return rest.length === part.recipe_ids.length ? part : { ...part, recipe_ids: rest };
    }),
  };
}

export function isOthers(part: BookPart): boolean {
  return part.id === OTHER_ID;
}

/** Saca la receta de su apartado y la deja en «Otras recetas», que se crea si hace falta. */
export function takeOutOfPart(selection: BookSelection, recipe: string): BookSelection {
  const ready = selection.parts.some(isOthers)
    ? selection
    : addPart(selection, OTHER_ID, OTHER_RECIPES);
  return putInPart(ready, recipe, OTHER_ID);
}

/** Quita el apartado. Sus recetas pasan a «Otras recetas». */
export function removePart(selection: BookSelection, id: string): BookSelection {
  const part = selection.parts.find((candidate) => candidate.id === id);
  if (!part || (isOthers(part) && part.recipe_ids.length > 0)) return selection;
  const emptied = part.recipe_ids.reduce(takeOutOfPart, selection);
  return { ...emptied, parts: emptied.parts.filter((candidate) => candidate.id !== id) };
}
