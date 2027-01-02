import type { RecipeSpaceMark, SpaceMemberView, SpaceNotice, SpaceView } from './types.js';

/** Letras que admite el nombre de un buzón o de una persona. */
export const SPACE_NAME_MAX = 60;

const list = new Intl.ListFormat('es', { type: 'conjunction' });

export function howManyRecipes(count: number): string {
  return count === 1 ? '1 receta' : `${count} recetas`;
}

export function howManyPeople(count: number): string {
  return count === 1 ? '1 persona' : `${count} personas`;
}

/** «Familia García y Amigos del pueblo». */
export function spaceNames(marks: RecipeSpaceMark[]): string {
  return list.format(marks.map((mark) => mark.name));
}

/** «La puso Rosa» o «La pusiste tú». Vacío si no está en ningún buzón. */
export function whoPutIt(marks: RecipeSpaceMark[]): string {
  if (marks.length === 0) return '';
  if (marks.some((mark) => mark.mine)) return 'La pusiste tú';
  const names = [...new Set(marks.map((mark) => mark.author_name || 'otra persona'))];
  return `${names.length === 1 ? 'La puso' : 'La pusieron'} ${list.format(names)}`;
}

/** «Tú, Lola y Ana»; si son muchas, «Tú, Lola, Ana y 5 más». */
export function peopleNames(members: SpaceMemberView[]): string {
  const names = [...members].sort((a, b) => Number(b.me) - Number(a.me)).map((m) => (m.me ? 'Tú' : m.name));
  if (names.length <= 4) return list.format(names);
  return `${names.slice(0, 3).join(', ')} y ${names.length - 3} más`;
}

/** Las demás personas encargadas, para saber a quién pedir algo. */
export function adminNames(space: SpaceView): string {
  const names = space.members.filter((member) => member.admin && !member.me).map((member) => member.name);
  return new Intl.ListFormat('es', { type: 'disjunction' }).format(names);
}

/** Situación de un buzón en el que no se está. */
export function statusLine(space: SpaceView): string {
  switch (space.status) {
    case 'waiting':
      return 'Esperando a que te acepten';
    case 'rejected':
      return 'No te han aceptado';
    case 'left':
      return 'Has salido de este buzón';
    case 'removed':
      return 'Te han sacado de este buzón';
    case 'closed':
      return 'Este buzón se ha cerrado';
    case 'active':
      return `${howManyPeople(space.members.length)} · ${howManyRecipes(space.recipe_count)}`;
  }
}

export function noticeText(notice: SpaceNotice): string {
  const space = notice.space_name;
  const person = notice.person;
  switch (notice.kind) {
    case 'join_request':
      return `${person ?? 'Alguien'} quiere entrar en ${space}`;
    case 'admitted':
      return `Ya estás en ${space}. Puedes ver sus recetas y poner las tuyas.`;
    case 'rejected':
      return `No te han aceptado en ${space}.`;
    case 'new_recipes':
      if (!person) {
        return notice.count === 1
          ? `Hay 1 receta nueva en ${space}.`
          : `Hay ${notice.count} recetas nuevas en ${space}.`;
      }
      return `${person} ha puesto ${howManyRecipes(notice.count)} en ${space}.`;
    case 'member_joined':
      return `${person ?? 'Una persona'} ha entrado en ${space}.`;
    case 'member_left':
      return `${person ?? 'Una persona'} ha salido de ${space}.`;
    case 'became_admin':
      return `Ahora eres persona encargada de ${space}. Puedes aceptar, invitar y sacar a gente, y quitar recetas.`;
    case 'removed':
      return `Te han sacado de ${space}. Conservas tus recetas y las que guardaste.`;
    case 'closed':
      return `Se ha cerrado el buzón ${space}. Conservas tus recetas y las que guardaste.`;
  }
}

/** «Hoy», «Ayer» o «3 de enero». */
export function noticeDay(at: number, now = new Date()): string {
  const date = new Date(at * 1000);
  const midnight = (day: Date): number => new Date(day.getFullYear(), day.getMonth(), day.getDate()).getTime();
  const days = Math.round((midnight(now) - midnight(date)) / 86_400_000);
  if (days <= 0) return 'Hoy';
  if (days === 1) return 'Ayer';
  return date.toLocaleDateString('es-ES', { day: 'numeric', month: 'long' });
}
