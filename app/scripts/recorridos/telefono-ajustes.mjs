// Mensajes directos, Ajustes y cuadros en teléfono, y qué pasa si algo falla.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['ajustes', 390, 844],
  ['ajustes', 740, 360],
  ['ajustes', 360, 640],
  ['averias', 390, 844],
]);
