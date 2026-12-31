import '@recetario/ui-shared/styles/tokens.css';
import '@recetario/ui-shared/styles/bento.css';
import { mount } from 'svelte';
import App from './App.svelte';

const target = document.getElementById('app');
if (target) {
  mount(App, { target });
}
