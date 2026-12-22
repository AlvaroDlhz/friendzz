// La portada: lo primero que ve quien abre friendzz en un navegador donde
// todavía no tiene perfil. Se decide sin arrancar el motor, para que salga al
// instante; el motor se descarga mientras tanto y arranca al pulsar «Abrir friendzz».

/**
 * Marca de que en este navegador ya hay un perfil con nombre. No vale
 * «friendzz.perfil»: era de los borradores antiguos y se borra al arrancar.
 */
const MARK = 'friendzz.hayPerfil';

/**
 * La base que crea el motor en su primer arranque (ver `web/worker.ts`).
 * Si existe, aquí ya se usó friendzz, aunque sea con una versión anterior a
 * la marca.
 */
const ENGINE_DB = 'friendzz';

/**
 * En desarrollo se ve siempre, aunque haya perfil, para revisarla; al entrar
 * se abre el perfil de siempre. En la web publicada nunca se fuerza.
 */
export const forced = import.meta.env.DEV;

/** ¿Hay ya un perfil en este navegador? Sin arrancar el motor. */
export async function hasProfile(): Promise<boolean> {
  try {
    if (localStorage.getItem(MARK)) return true;
  } catch {
    // Sin acceso al almacenamiento, se mira la base.
  }
  try {
    // Sin `databases()` no se puede saber sin crearla: se ve la portada una
    // vez y, al entrar, el perfil que hubiera carga igual.
    if (typeof indexedDB?.databases !== 'function') return false;
    const list = await indexedDB.databases();
    return list.some((db) => db.name === ENGINE_DB);
  } catch {
    return false;
  }
}

/** Apunta que ya hay perfil, para no volver a enseñar la portada. */
export function rememberProfile(): void {
  try {
    localStorage.setItem(MARK, '1');
  } catch {
    // Sin la marca, la base del motor basta para reconocerlo.
  }
}

/** Se recargó desde «Reintentar», ya pasada la portada. Solo cuenta una vez. */
const RETRY = 'friendzz.reintento';

/**
 * Vuelve a empezar el arranque. Al recargar, el navegador corta las descargas
 * a medias y cierra el motor de esta página antes de abrir la nueva: nunca hay
 * dos con el mismo perfil.
 */
export function retryStart(): void {
  try {
    sessionStorage.setItem(RETRY, '1');
  } catch {
    // Sin la marca, quien no tenga perfil vuelve a ver la portada.
  }
  location.reload();
}

export function retrying(): boolean {
  try {
    const again = sessionStorage.getItem(RETRY) !== null;
    sessionStorage.removeItem(RETRY);
    return again;
  } catch {
    return false;
  }
}

/**
 * Descarga el motor a la caché del navegador sin arrancarlo: no crea ningún
 * dato, así que quien solo mira la portada la vuelve a ver la próxima vez.
 * Espera a que la página esté quieta para no quitarle sitio a la portada.
 */
export function preloadEngine(): void {
  const url = new URL('./web/pkg/friendzz_web_bg.wasm', import.meta.url).href;
  const go = () => {
    void fetch(url, { priority: 'low' } as RequestInit)
      // Hay que leerla entera para que quede guardada.
      .then((res) => (res.ok ? res.arrayBuffer() : null))
      .catch(() => {});
  };
  const idle = () =>
    'requestIdleCallback' in window ? requestIdleCallback(go, { timeout: 3000 }) : setTimeout(go, 1000);
  if (document.readyState === 'complete') idle();
  else addEventListener('load', idle, { once: true });
}
