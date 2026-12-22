// Un teléfono de 375×667, en vertical y apaisado, y el más pequeño en inglés.
// Además, una llamada apaisada.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 375, 667],
  ['estreno', 667, 375],
  ['compania', 375, 667],
  ['compania', 667, 375],
  ['estreno', 360, 640, { lang: 'en' }],
  ['llamada', 740, 360],
]);
