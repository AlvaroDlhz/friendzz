// En qué aparato estamos. El único sitio donde se mira: el resto pregunta aquí.
// (`public/compat.js` repite `ipad` porque corre donde esto no se puede cargar.)

const agent = navigator.userAgent;

/** Un iPad. Se presenta como un Mac, pero ningún Mac tiene pantalla táctil. */
export const ipad =
  /iPad/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);

/**
 * Un iPad con el motor de Safari, que es el que borra los datos de las webs
 * que no se visitan. `GestureEvent` solo existe en ese motor.
 */
export const ipadWebKit = ipad && 'GestureEvent' in window;

/** Abierta desde su icono en la pantalla de inicio, no en una pestaña. */
export const installed =
  (navigator as Navigator & { standalone?: boolean }).standalone === true ||
  matchMedia('(display-mode: standalone)').matches;

const android = /Android/.test(agent);

/** Aquí los avisos del sistema solo los puede enseñar el service worker. */
export const noticesByWorker = ipad || android;

/** En iPad solo hay avisos del sistema si se abre desde la pantalla de inicio. */
export const noticesNeedInstall = ipad && !installed && !('Notification' in window);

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
export const about = (): string => (ipad || android ? (window.friendzzAbout?.() ?? '') : '');
