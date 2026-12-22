// El teléfono más pequeño en otros idiomas: los textos largos caben.
// Además, fotos y audios apaisados.
// necesita: app/src/lib/phone.svelte.ts
import { varios } from './comun/telefono.mjs';

await varios([
  ['estreno', 360, 640, { lang: 'pt' }],
  ['estreno', 640, 360, { lang: 'pt' }],
  ['estreno', 360, 640, { lang: 'it' }],
  ['estreno', 640, 360, { lang: 'it' }],
  ['fotos', 740, 360],
]);
