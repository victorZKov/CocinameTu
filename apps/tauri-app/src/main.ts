import '@recetario/ui-shared/styles/tokens.css';
import '@recetario/ui-shared/styles/bento.css';
import { watchSystemTextSize } from '@recetario/ui-shared';
import { mount } from 'svelte';
import App from './App.svelte';

// Antes de montar, para que la primera pantalla ya salga con el tamaño del sistema.
watchSystemTextSize();

const target = document.getElementById('app');
if (target) {
  mount(App, { target });
}
