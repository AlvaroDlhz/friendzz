import { mount } from 'svelte';
import './app.css';
import './tablet.css';
import App from './App.svelte';
import { prepareHomeScreen } from './lib/homeScreen';
import { startTablet } from './lib/tablet.svelte';

// Con la marca, `public/compat.js` ya ha explicado que aquí no puede funcionar.
if (!document.documentElement.hasAttribute('data-incompatible')) {
  prepareHomeScreen();
  startTablet();
  // Si avisó de que no arrancaba y al final sí, sobra.
  document.getElementById('friendzz-compat')?.remove();
  mount(App, { target: document.getElementById('app')! });
}
