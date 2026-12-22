// Un teléfono de 430×932, en vertical y apaisado, y la letra muy grande apaisada.
// Además, una llamada.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 430, 932],
  ['estreno', 932, 430],
  ['compania', 430, 932],
  ['compania', 932, 430],
  ['estreno', 844, 390, { letra: 1.6 }],
  ['llamada', 390, 844],
]);
