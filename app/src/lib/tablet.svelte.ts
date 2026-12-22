// Los aspectos de tableta y de teléfono: quién los tiene y lo que solo hace
// falta con el dedo.
//
// Este es el único sitio que decide entre escritorio, tableta y teléfono. Los
// componentes miran `tablet.on` (se maneja con el dedo, sea cual sea el tamaño)
// y `tablet.phone`; los estilos, el atributo `data-tablet` de la página: sin él,
// nada de `tablet.css` ni de `phone.css` se aplica y el escritorio queda como
// siempre. El teléfono es una disposición más, `data-tablet="phone"`: hereda lo
// táctil de `tablet.css` y `phone.css` pone el resto.

import { ipad, SMALLEST_TABLET } from './device';

/** Desde este ancho caben columnas fijas junto al chat. */
const COLUMNS_FROM = 1000;

/** Lo que tarda una pulsación larga, algo menos que la del sistema. */
const HOLD_MS = 420;
/** Lo que puede temblar el dedo sin dejar de estar quieto. */
const STILL_PX = 10;
/** Junto al borde mandan los gestos del navegador y del sistema: volver atrás. */
const EDGE_PX = 40;
const SWIPE_PX = 64;

export type Side = 'left' | 'right';

/**
 * Manda con qué se maneja, no el ancho: el dedo como puntero principal. Un
 * portátil con pantalla táctil tiene ratón o panel como principal y sigue
 * siendo escritorio. No se mira `hover`: algunas tabletas con lápiz dicen que lo
 * tienen. El iPad se da a conocer como un Mac, pero con pantalla táctil; así
 * sigue siendo tableta también con teclado y panel.
 */
const coarse = matchMedia('(pointer: coarse)');
/** En un convertible, si queda un ratón o un panel a mano, es un escritorio. */
const fine = matchMedia('(any-pointer: fine)');
const agent = navigator.userAgent;
type Aspect = 'desktop' | 'tablet' | 'phone';
/** El aspecto de teléfono ha fallado aquí: se usa el de tableta, que también cabe. */
let phoneFailed = false;
function aspect(): Aspect {
  // Solo ahí: en Android, el lápiz también cuenta como puntero fino.
  if (/Windows|CrOS/.test(agent) && fine.matches) return 'desktop';
  if (!coarse.matches && !ipad) return 'desktop';
  return !phoneFailed && Math.min(screen.width, screen.height) < SMALLEST_TABLET ? 'phone' : 'tablet';
}

class Tablet {
  /** Se maneja con el dedo: tableta o teléfono. */
  on = $state(false);
  /** De las dos, un teléfono: una sola cosa en pantalla. */
  phone = $state(false);
  width = $state(innerWidth);
  /** Lo que se mira pide toda la pantalla: las columnas se guardan. */
  roomy = $state(false);
  /** Hay una llamada en marcha: sus botones no pueden quedar en una barra guardada. */
  call = $state(false);
  /** Lo que abarca la vista, sin lo que tapa el teclado. */
  seen = $state({ top: 0, height: innerHeight });
  /** El nombre de lo que se mantiene pulsado: con ratón sale al señalarlo. */
  hint = $state<{ text: string; x: number; y: number } | null>(null);
  /** La barra abierta por encima de lo demás. */
  drawer = $state<Side | null>(null);
  /** Con columnas fijas o, si no caben, con las dos barras guardadas. En teléfono, ni unas ni otras. */
  layout = $derived<'columns' | 'drawers' | 'phone'>(
    this.phone ? 'phone' : this.width >= COLUMNS_FROM && !this.roomy ? 'columns' : 'drawers',
  );
}
export const tablet = new Tablet();

const root = document.documentElement;

/** Lo que se ve de la página: el teclado en pantalla tapa el resto. */
function measure() {
  tablet.width = innerWidth;
  const view = visualViewport;
  // Con la página ampliada con los dedos, lo visible es solo un trozo.
  if (!tablet.on || !view || view.scale > 1.01) return;
  // Lo último del chat no se queda detrás del teclado.
  const lists = [...document.querySelectorAll<HTMLElement>('.chat .scroller')].map((el) => ({
    el,
    left: el.scrollHeight - el.scrollTop - el.clientHeight,
  }));
  tablet.seen = { top: view.offsetTop, height: view.height };
  root.style.setProperty('--seen-h', `${view.height}px`);
  root.style.setProperty('--seen-top', `${view.offsetTop}px`);
  const covered = Math.max(0, innerHeight - view.height - view.offsetTop);
  root.style.setProperty('--keyboard', `${covered}px`);
  root.toggleAttribute('data-keyboard', covered > 120);
  for (const { el, left } of lists) if (left < 80) el.scrollTop = el.scrollHeight;
  // El campo donde se escribe, a la vista. El tablero lo hace por su cuenta.
  const field = document.activeElement;
  if (covered > 120 && writes(field) && !field!.closest('.board, .composer')) {
    const show = () => field!.scrollIntoView({ block: 'nearest' });
    requestAnimationFrame(show);
    // En teléfono los cuadros se recolocan con el teclado: se mira otra vez.
    if (tablet.phone) setTimeout(show, 150);
  }
}

/** En tableta la página llega hasta el borde redondeado; `tablet.css` deja el hueco. */
const viewport = document.querySelector<HTMLMetaElement>('meta[name="viewport"]');
const plain = viewport?.content ?? '';

let decided: Aspect = 'desktop';
function decide() {
  decided = aspect();
  tablet.on = decided !== 'desktop';
  tablet.phone = decided === 'phone';
  if (tablet.phone) tablet.drawer = null;
  if (viewport) viewport.content = tablet.on ? `${plain}, viewport-fit=cover` : plain;
  if (!tablet.on) {
    tablet.drawer = null;
    for (const name of ['--seen-h', '--seen-top', '--keyboard']) root.style.removeProperty(name);
    root.removeAttribute('data-keyboard');
  }
  measure();
}

/** Hasta recargar, como tableta: con las barras guardadas y todo a mano. */
export function withoutPhone() {
  phoneFailed = true;
  decide();
}

/** Un plegable cambia de pantalla al abrirlo: pasa de teléfono a tableta. */
function onResize() {
  if (aspect() === decided) measure();
  else decide();
}

// ── Pulsación larga: el clic derecho del dedo ─────────────────────────

let hold: ReturnType<typeof setTimeout> | undefined;
let from: { x: number; y: number; swipe: boolean } | null = null;
/** Hasta cuándo se descartan el clic y el menú del propio sistema. */
let heldUntil = 0;

const writes = (el: Element | null) => !!el?.closest('input, textarea, select, [contenteditable="true"]');

/** Desliza hacia los lados por su cuenta, así que el gesto es suyo. */
function slides(el: Element | null): boolean {
  for (let at = el; at && at !== document.body; at = at.parentElement) {
    if (at.matches('canvas, input, textarea, dialog, .viewer, .toolbar, .audio, [data-swipes]')) return true;
    if (at.scrollWidth > at.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(at).overflowX)) return true;
  }
  return false;
}

/** Enseña el nombre de un botón que solo tiene dibujo, o de lo que no cabe. */
function name(target: Element | null, x: number, y: number): boolean {
  const owner = target?.closest<HTMLElement>('[title]');
  const text = owner?.title.replace(/ \((?:Ctrl|Esc|[A-Z←→]\b).*\)$/, '');
  if (!owner || !text) return false;
  // Si ya se lee entero ahí mismo, no aporta nada.
  const shown = [owner, ...owner.querySelectorAll<HTMLElement>('*')].some(
    (el) => el.childElementCount === 0 && el.textContent?.trim() === text && el.clientWidth > 1 && el.scrollWidth <= el.clientWidth,
  );
  if (shown) return false;
  tablet.hint = { text, x, y };
  clearTimeout(hintTimer);
  hintTimer = setTimeout(() => (tablet.hint = null), 2500);
  return true;
}
let hintTimer: ReturnType<typeof setTimeout> | undefined;

function onTouchStart(e: TouchEvent) {
  tablet.hint = null;
  // Un dedo nuevo siempre cuenta: lo que se descartaba era del anterior.
  if (e.touches.length === 1) heldUntil = 0;
  clearTimeout(hold);
  if (!tablet.on || e.touches.length !== 1) {
    from = null;
    return;
  }
  const { clientX: x, clientY: y } = e.touches[0];
  const target = e.target as Element | null;
  const inside = x > EDGE_PX && x < innerWidth - EDGE_PX;
  from = { x, y, swipe: tablet.drawer !== null || (inside && !slides(target)) };
  // En el tablero, dejar el dedo quieto antes de dibujar no pide ningún menú.
  if (writes(target) || target?.closest('canvas')) return;
  hold = setTimeout(() => {
    // Con el lápiz dibujando, lo que lleva rato apoyado es la palma.
    if (document.querySelector('[data-palm]')) return;
    // Quien tenga menú con el clic derecho lo recoge; los demás, ni se enteran.
    const taken = !target?.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 2 }),
    );
    if (!taken && !name(target, x, y)) return;
    from = null;
    heldUntil = Infinity;
    navigator.vibrate?.(10);
  }, HOLD_MS);
}

function onTouchMove(e: TouchEvent) {
  if (!from) return;
  const { clientX, clientY } = e.touches[0];
  if (Math.hypot(clientX - from.x, clientY - from.y) > STILL_PX) clearTimeout(hold);
}

function onTouchEnd(e: TouchEvent) {
  clearTimeout(hold);
  if (heldUntil === Infinity) {
    // El dedo se levanta del menú recién abierto: no es una pulsación.
    heldUntil = performance.now() + 400;
    if (e.cancelable) e.preventDefault();
  }
  const start = from;
  from = null;
  if (!start?.swipe || e.type === 'touchcancel' || tablet.layout !== 'drawers' || !document.querySelector('.shell')) return;
  const { clientX, clientY } = e.changedTouches[0];
  const dx = clientX - start.x;
  if (Math.abs(dx) < SWIPE_PX || Math.abs(dx) < 2 * Math.abs(clientY - start.y)) return;
  const toward: Side = dx > 0 ? 'left' : 'right';
  // Con una abierta, deslizar hacia su lado la cierra.
  if (tablet.drawer) {
    if (tablet.drawer !== toward) tablet.drawer = null;
  } else tablet.drawer = toward;
}

/** El menú del sistema, en Android, llega después del nuestro: sobra. */
function onSystemMenu(e: MouseEvent) {
  if (!e.isTrusted || performance.now() > heldUntil) return;
  e.preventDefault();
  e.stopImmediatePropagation();
}

/** Tocar un mensaje enseña sus botones, como al pasar el ratón. */
let touched: Element | null = null;
function onTap(e: MouseEvent) {
  if (!tablet.on) return;
  // Una nota al pie se lee con un toque: no hace otra cosa.
  const note = (e.target as Element | null)?.closest('sup[title]');
  if (note) name(note, e.clientX, e.clientY);
  if (performance.now() < heldUntil) {
    e.preventDefault();
    e.stopImmediatePropagation();
    return;
  }
  const next = (e.target as Element | null)?.closest('.tile, .msg') ?? null;
  if (next === touched) return;
  touched?.removeAttribute('data-touched');
  next?.setAttribute('data-touched', '');
  touched = next;
}

/**
 * Lo que se arrastra con el dedo y no desliza la página. Al soltarlo deprisa,
 * Chrome le calcula una inercia aunque `touch-action` sea `none`, y mientras
 * dura (más de medio segundo) se come el `click` del toque siguiente: se
 * dibujaba un trazo rápido y la barra no respondía. Quedándose con el
 * movimiento no hay inercia.
 */
export function drags(node: HTMLElement) {
  const move = (e: TouchEvent) => {
    if (tablet.on && e.cancelable) e.preventDefault();
  };
  node.addEventListener('touchmove', move, { passive: false });
  return { destroy: () => node.removeEventListener('touchmove', move) };
}

/** Pasar de una cosa a otra deslizando dentro de `node`. */
export function swipes(node: HTMLElement, go: { left: () => void; right: () => void }) {
  let at: { x: number; y: number } | null = null;
  const start = (e: TouchEvent) => {
    const zoomed = (visualViewport?.scale ?? 1) > 1.01;
    const x = e.touches[0].clientX;
    const edge = x < EDGE_PX || x > innerWidth - EDGE_PX;
    const own = (e.target as Element).closest('video, input');
    at = tablet.on && e.touches.length === 1 && !zoomed && !edge && !own ? { x, y: e.touches[0].clientY } : null;
  };
  const end = (e: TouchEvent) => {
    if (!at) return;
    const dx = e.changedTouches[0].clientX - at.x;
    const dy = e.changedTouches[0].clientY - at.y;
    at = null;
    if (Math.abs(dx) < SWIPE_PX || Math.abs(dx) < 2 * Math.abs(dy)) return;
    if (dx < 0) go.left();
    else go.right();
  };
  node.dataset.swipes = '';
  node.addEventListener('touchstart', start, { passive: true });
  node.addEventListener('touchend', end, { passive: true });
  return {
    update: (next: typeof go) => void (go = next),
    destroy() {
      node.removeEventListener('touchstart', start);
      node.removeEventListener('touchend', end);
    },
  };
}

/** Se llama una vez, antes de pintar nada. */
export function startTablet() {
  decide();
  coarse.addEventListener('change', decide);
  fine.addEventListener('change', decide);
  addEventListener('resize', onResize);
  visualViewport?.addEventListener('resize', measure);
  visualViewport?.addEventListener('scroll', measure);
  addEventListener('touchstart', onTouchStart, { passive: true, capture: true });
  addEventListener('touchmove', onTouchMove, { passive: true, capture: true });
  addEventListener('touchend', onTouchEnd, { passive: false, capture: true });
  addEventListener('touchcancel', onTouchEnd, { capture: true });
  addEventListener('contextmenu', onSystemMenu, { capture: true });
  addEventListener('click', onTap, { capture: true });
  $effect.root(() => {
    $effect(() => {
      if (tablet.on) root.dataset.tablet = tablet.layout;
      else delete root.dataset.tablet;
    });
    $effect(() => {
      root.toggleAttribute('data-call', tablet.on && tablet.call && tablet.layout === 'drawers');
    });
    $effect(() => {
      if (tablet.drawer) root.dataset.drawer = tablet.drawer;
      else delete root.dataset.drawer;
    });
  });
  if (tablet.on) root.dataset.tablet = tablet.layout;
}
