// Quien ya usaba la web de main en su teléfono recibe la nueva: servidores,
// mensajes, borradores, tablero, fotos y ajustes siguen ahí, y también si se
// vuelve a la anterior. Deja capturas de antes y de después.
// necesita: app/src/lib/phone.svelte.ts
const { TELEFONO } = process.env;
// Aquí la primera versión es la de main, que es la que crea el perfil. A cada
// recorrido ya le llegan cambiadas.
if (TELEFONO === undefined) process.argv.splice(2, 2, process.argv[3], process.argv[2]);
const { varios } = await import('./comun/telefono.mjs');

await varios([['publicado', 390, 844]]);
