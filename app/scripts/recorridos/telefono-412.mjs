// Un teléfono de 412×915, en vertical y apaisado, y el más pequeño apaisado en inglés.
// Además, tablero, calendario, tareas y wiki apaisados.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 412, 915],
  ['estreno', 915, 412],
  ['compania', 412, 915],
  ['compania', 915, 412],
  ['estreno', 640, 360, { lang: 'en' }],
  ['paginas', 740, 360],
]);
