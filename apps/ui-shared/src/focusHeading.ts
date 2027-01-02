import { tick } from 'svelte';

/** Lleva el foco al encabezado de lo que se acaba de enseñar, para que el lector de pantalla lo lea. */
export async function focusHeading(root: ParentNode | undefined): Promise<void> {
  await tick();
  const heading = root?.querySelector('h1');
  if (!heading) return;
  heading.tabIndex = -1;
  heading.focus();
}
