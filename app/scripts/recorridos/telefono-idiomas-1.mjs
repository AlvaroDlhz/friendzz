// El teléfono más pequeño en otros idiomas: los textos largos caben.
// Además, tablero, calendario, tareas y wiki.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 360, 640, { lang: 'fr' }],
  ['estreno', 640, 360, { lang: 'fr' }],
  ['estreno', 360, 640, { lang: 'de' }],
  ['estreno', 640, 360, { lang: 'de' }],
  ['paginas', 390, 844],
]);
