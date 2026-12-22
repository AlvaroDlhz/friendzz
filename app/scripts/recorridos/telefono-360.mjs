// Un teléfono de 360×640, en vertical y apaisado, y la letra del sistema muy grande.
// Además, tablero, calendario, tareas y wiki.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 360, 640],
  ['estreno', 640, 360],
  ['compania', 360, 640],
  ['compania', 640, 360],
  ['estreno', 360, 640, { letra: 1.6 }],
  ['paginas', 360, 640],
]);
