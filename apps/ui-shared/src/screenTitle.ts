import type { AddWay, AppView } from './types.js';

const addWays: Record<AddWay, string> = {
  speak: 'Dictar una receta',
  photo: 'Receta de una foto',
  write: 'Escribir una receta',
  web: 'Receta de internet',
  paste: 'Pegar una receta',
};

const bookPanels = {
  recipes: 'Recetas del libro',
  text: 'Título y dedicatoria',
  cover: 'La tapa del libro',
  chapters: 'Apartados del libro',
  part: 'Un apartado del libro',
  done: 'Tu libro está hecho',
};

const settingsPanels = {
  copy: 'Guardar una copia',
  restore: 'Restaurar copia',
  computer: 'Ver en el ordenador',
  mailbox: 'Recibir recetas de la familia',
  privacy: 'Privacidad',
};

const spacesPanels = {
  create: 'Crear un buzón',
  paste: 'Tengo una invitación',
};

const spacePanels = {
  people: 'Personas del buzón',
  person: 'Una persona del buzón',
  invite: 'Invitar a alguien',
  rename: 'Cambiar el nombre',
  add: 'Poner una receta',
};

/**
 * El nombre de la pantalla, para el título de la página. `recipe` es el de la receta abierta y
 * `space`, el del buzón abierto.
 */
export function screenTitle(view: AppView, recipe: string | undefined, space?: string): string {
  return `${screenName(view, recipe, space)} · CocinameTu`;
}

function screenName(view: AppView, recipe: string | undefined, space: string | undefined): string {
  switch (view.name) {
    case 'welcome':
      return `Para empezar, paso ${view.step + 1}`;
    case 'home':
      return 'Inicio';
    case 'recipes':
      return 'Tus recetas';
    case 'add': {
      if (!view.way) return 'Añadir una receta';
      // Dictar y escribir preguntan una cosa por pantalla.
      const steps = view.way === 'speak' || view.way === 'write';
      return steps ? `${addWays[view.way]}, paso ${(view.step ?? 0) + 1}` : addWays[view.way];
    }
    case 'book':
      return view.panel ? bookPanels[view.panel] : 'El libro de tu familia';
    case 'settings':
      return view.panel ? settingsPanels[view.panel] : 'Ajustes';
    case 'recipe':
      return recipe ?? 'Receta';
    case 'edit':
      return recipe ? `Corregir: ${recipe}` : 'Corregir la receta';
    case 'cook':
      return recipe ? `Cocinar: ${recipe}` : 'Cocinar';
    case 'put':
      return recipe ? `Poner en un buzón: ${recipe}` : 'Poner en un buzón';
    case 'spaces':
      return view.panel ? spacesPanels[view.panel] : 'Buzones';
    case 'space':
      return [view.panel && spacePanels[view.panel], space ?? 'Buzón'].filter(Boolean).join(': ');
    case 'join':
      return 'Invitación a un buzón';
    case 'notices':
      return 'Avisos';
  }
}
