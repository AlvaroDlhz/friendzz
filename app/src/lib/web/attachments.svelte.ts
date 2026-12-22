/**
 * Si `sw.js` ya atiende esta página y, con él, las direcciones de los adjuntos.
 * Mientras no, `fileUrl` no da ninguna: pedirla antes de tiempo la contestaría
 * el servidor de la web, con un error, y la imagen se quedaría rota.
 * `failed`: este navegador no deja ponerlo en marcha y ya no va a llegar.
 */
export const attachments = $state({ served: false, failed: false });
