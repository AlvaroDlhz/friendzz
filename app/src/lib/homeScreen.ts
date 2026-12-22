// friendzz en la pantalla de inicio del iPad o del iPhone. Safari puede borrar lo guardado
// si se pasa una semana sin entrar; instalada, no. Pero lo instalado tiene sus
// propios datos: conviene decirlo antes de crear el perfil, no después.
import { appleWebKit, installed, ipad, iphone } from './device';

const SEEN = 'friendzz.avisoIpad';

/**
 * Lo que piden el iPad y el iPhone para instalarla con su nombre y su icono. Se añade solo
 * ahí: con el manifiesto puesto para todos, Chrome de escritorio enseñaría un
 * botón de instalar.
 */
export function prepareHomeScreen(): void {
  if (!ipad && !iphone) return;
  const base = import.meta.env.BASE_URL;
  const link = (rel: string, href: string) => {
    const el = document.createElement('link');
    el.rel = rel;
    el.href = `${base}ipad/${href}`;
    document.head.append(el);
  };
  const meta = (name: string, content: string) => {
    const el = document.createElement('meta');
    el.name = name;
    el.content = content;
    document.head.append(el);
  };
  link('manifest', 'app.webmanifest');
  link('apple-touch-icon', 'icono-180.png');
  meta('apple-mobile-web-app-capable', 'yes');
  meta('apple-mobile-web-app-title', 'friendzz');
}

/**
 * ¿Puede este navegador borrar el perfil por su cuenta? En iPad y iPhone, siempre que no
 * se abra desde la pantalla de inicio. Se le pide que conserve los datos, pero
 * WebKit no dice que concederlo libre del plazo: no basta para callar el aviso.
 */
export function dataAtRisk(): boolean {
  if (!appleWebKit || installed) return false;
  void navigator.storage?.persist?.().catch(() => {});
  return true;
}

/** Ya se le explicó en este navegador. */
export function riskSeen(): boolean {
  try {
    return localStorage.getItem(SEEN) !== null;
  } catch {
    return false;
  }
}

export function rememberRisk(): void {
  try {
    localStorage.setItem(SEEN, '1');
  } catch {
    // Sin dónde apuntarlo, se vuelve a explicar otro día.
  }
}
