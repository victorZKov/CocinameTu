import '@recetario/ui-shared/styles/tokens.css';
import '@recetario/ui-shared/styles/bento.css';
import { mount } from 'svelte';
import App from './App.svelte';

if ('serviceWorker' in navigator && import.meta.env.PROD) {
  window.addEventListener('load', () => {
    void navigator.serviceWorker.register('/sw.js');
  });
}

const target = document.getElementById('app');
if (target) {
  mount(App, { target });
}
