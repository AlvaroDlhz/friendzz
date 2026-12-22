// Un teléfono de 390×844, en vertical y apaisado, y palabras largas con la letra algo grande.
// Además, fotos y audios.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 390, 844],
  ['estreno', 844, 390],
  ['compania', 390, 844],
  ['compania', 844, 390],
  ['estreno', 390, 844, { lang: 'de', letra: 1.3 }],
  ['fotos', 390, 844],
]);
