// En qué aparato estamos. El único sitio donde se mira: el resto pregunta aquí.
// (`public/compat.js` repite `ipad` porque corre donde esto no se puede cargar.)

const agent = navigator.userAgent;

/** El lado corto de la pantalla, no de la ventana: por debajo es un teléfono. */
export const SMALLEST_TABLET = 600;

/** Un iPad o un iPhone que pide la versión de escritorio: se presentan como un Mac, pero ningún Mac tiene pantalla táctil. */
const disguised = /Macintosh/.test(agent) && navigator.maxTouchPoints > 1;
const small = Math.min(screen.width, screen.height) < SMALLEST_TABLET;

export const iphone = /iPhone|iPod/.test(agent) || (disguised && small);
export const ipad = /iPad/.test(agent) || (disguised && !small);
const ios = iphone || ipad;

/**
 * Un iPad o un iPhone con el motor de Safari, que es el que borra los datos de
 * las webs que no se visitan. `GestureEvent` solo existe en ese motor.
 */
export const appleWebKit = ios && 'GestureEvent' in window;

/** Un texto escrito para el iPad, ya traducido, dicho para el iPhone si es lo que hay. */
export const forThisDevice = (text: string): string =>
  iphone ? text.replaceAll('iPadOS', 'iOS').replaceAll('iPad', 'iPhone') : text;

/** Abierta desde su icono en la pantalla de inicio, no en una pestaña. */
export const installed =
  (navigator as Navigator & { standalone?: boolean }).standalone === true ||
  matchMedia('(display-mode: standalone)').matches;

const android = /Android/.test(agent);

/** Aquí los avisos del sistema solo los puede enseñar el service worker. */
export const noticesByWorker = ios || android;

/** En iPad y iPhone solo hay avisos del sistema si se abre desde la pantalla de inicio. */
export const noticesNeedInstall = ios && !installed && !('Notification' in window);

declare global {
  interface Window {
    /** De `public/compat.js`. */
    friendzzAbout?: () => string;
  }
}

/**
 * Aparato, navegador y qué falta, para leerlo en una captura si no arranca.
 * En computadora, nada: ahí la pantalla de error se queda como está.
 */
export const about = (): string => (ios || android ? (window.friendzzAbout?.() ?? '') : '');
