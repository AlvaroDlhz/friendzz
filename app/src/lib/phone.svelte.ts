// Dónde se está en el teléfono, y el camino para volver.
//
// Hay una sola cosa en pantalla: una de las tres principales (Inicio, Mensajes,
// Servidores), los canales de un servidor o un chat. Casi todo sale de
// `app.view`; aquí solo se añade cuál de las principales es.
//
// Cada paso hacia dentro es una entrada del historial del navegador, con el
// camino entero dentro. Así funcionan el botón atrás de Android, el gesto de
// iPhone y recargar: si el sistema cierra la pestaña, se vuelve al mismo sitio.
// En la dirección no se escribe nada.

import { tick, untrack } from 'svelte';
import { app } from './state.svelte';
import { tablet, withoutPhone } from './tablet.svelte';

export type Root = 'home' | 'messages' | 'servers';
export type Screen = Root | 'channels' | 'chat';

interface Spot {
  root: Root;
  dm?: string;
  server?: string;
  channel?: string;
  /** Con la conversación de un mensaje abierta. */
  thread?: true;
  /** Con un cuadro, un menú o una foto por encima. */
  over?: true;
  /** Dentro de ese cuadro, en una de sus secciones. */
  deep?: true;
}

/** Lo que tapa la pantalla. Las copias que se desvanecen llevan `inert`. */
const OVER = ['dialog[open]', '[role="menu"]', '.picker', '.viewer', '[role="dialog"]']
  .map((s) => `${s}:not([inert])`)
  .join(', ');

class Phone {
  root = $state<Root>('home');
  over = $state(false);
  /** Un paso más adentro en el cuadro abierto: cómo salir de él. */
  leave = $state.raw<(() => void) | null>(null);
  /** El camino hasta aquí; el último es donde se está. */
  path = $state.raw<Spot[]>([]);
  screen = $derived.by<Screen>(() => {
    if (app.chatKey || app.entering) return 'chat';
    return app.view.kind === 'server' ? 'channels' : this.root;
  });

  show(root: Root) {
    this.root = root;
    if (app.view.kind !== 'home') app.openHome();
  }

  back() {
    if (this.path.length > 1) return history.back();
    // Se entró directamente aquí, desde un aviso: se sube un nivel.
    const v = app.view;
    if (app.thread) app.closeThread();
    else if (v.kind === 'server' && v.channel) app.leaveChannel();
    else app.openHome();
  }
}
export const phone = new Phone();

function here(): Spot {
  const v = app.view;
  const spot: Spot = { root: phone.root };
  if (v.kind === 'dm') spot.dm = v.chat;
  if (v.kind === 'server') {
    spot.server = v.server;
    if (v.channel) spot.channel = v.channel;
  }
  if (app.thread) spot.thread = true;
  if (phone.over) {
    spot.over = true;
    if (phone.leave) spot.deep = true;
  }
  return spot;
}

const depth = (s: Spot) =>
  (s.dm || s.channel ? 2 : s.server ? 1 : 0) + (s.thread ? 1 : 0) + (s.over ? 1 : 0) + (s.deep ? 1 : 0);
const same = (a: Spot | undefined, b: Spot) =>
  !!a &&
  a.root === b.root &&
  a.dm === b.dm &&
  a.server === b.server &&
  a.channel === b.channel &&
  !a.thread === !b.thread &&
  !a.over === !b.over &&
  !a.deep === !b.deep;

/** Se ha pedido al navegador que retroceda y aún no lo ha hecho. */
let moving: ReturnType<typeof setTimeout> | undefined;

function write(path: Spot[], push: boolean) {
  const state = { ...history.state, friendzz: path };
  try {
    if (push) history.pushState(state, '');
    else history.replaceState(state, '');
    phone.path = path;
  } catch {
    // Safari se niega si hay muchos pasos seguidos. Sin historial, el botón de
    // volver sube un nivel (`back`), y al siguiente paso se intenta otra vez.
    phone.path = path.slice(-1);
  }
}

/** Pone el historial al día con lo que hay en pantalla. */
function sync() {
  if (moving !== undefined || app.entering) return;
  const now = here();
  const path = phone.path;
  const top = path.at(-1);
  if (same(top, now)) return;
  let at = path.length - 1;
  while (at >= 0 && !same(path[at], now)) at--;
  if (at >= 0) {
    // Ya se había pasado por aquí: se retrocede, sin dejar pasos de más.
    moving = setTimeout(() => {
      // El navegador no ha querido: se da por bueno donde está.
      moving = undefined;
      write([now], false);
    }, 800);
    history.go(at - (path.length - 1));
  } else if (top && depth(now) > depth(top)) write([...path, now], true);
  else write([...path.slice(0, -1), now], false);
}

function onPop(e: PopStateEvent) {
  const path = e.state?.friendzz as Spot[] | undefined;
  if (!path?.length) return;
  phone.path = path;
  if (moving !== undefined) {
    // Lo pedimos nosotros: la pantalla ya está donde toca.
    clearTimeout(moving);
    moving = undefined;
  } else visit(path[path.length - 1]);
  sync();
}

/** Lleva la pantalla a un sitio del camino. */
function visit(to: Spot) {
  if (phone.over && !to.over) {
    closeTop();
    watch();
  } else if (phone.leave && !to.deep) {
    // Con otro cuadro encima, atrás solo cierra ese.
    if (document.querySelectorAll(OVER).length > 1) closeTop();
    else phone.leave();
  }
  if (app.thread && !to.thread) app.closeThread();
  const now = here();
  if (now.root === to.root && now.dm === to.dm && now.server === to.server && now.channel === to.channel) return;
  phone.root = to.root;
  const known = to.dm
    ? to.dm === app.notesChat || app.contacts.some((c) => c.chat === to.dm)
    : !to.server || app.servers.some((s) => s.id === to.server);
  const fail = () => {};
  if (!known || (!to.dm && !to.server)) app.openHome();
  else if (to.dm) void app.openDm(to.dm).catch(fail);
  else if (to.channel) void app.openServerChannel(to.server!, to.channel).catch(fail);
  else if (now.server === to.server) app.leaveChannel();
  else void app.openServer(to.server!).catch(fail);
}

/** Cierra lo que esté más arriba, por el mismo camino que con Escape. */
function closeTop() {
  const all = document.querySelectorAll<HTMLElement>(OVER);
  const top = all[all.length - 1];
  if (!top) return;
  if (top instanceof HTMLDialogElement) top.dispatchEvent(new Event('cancel', { cancelable: true }));
  else top.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
}

function watch() {
  phone.over = document.querySelector(OVER) !== null;
}

/** Tocar fuera de un menú solo lo cierra: no pulsa lo que haya debajo. */
let outside = false;
function onPointerDown(e: PointerEvent) {
  const menu = document.querySelector('[role="menu"]:not([inert]), .picker:not([inert])');
  outside = !!menu && !menu.contains(e.target as Node);
}
function onClick(e: MouseEvent) {
  if (!outside) return;
  outside = false;
  e.preventDefault();
  e.stopPropagation();
}

/** Los ajustes en teléfono: una lista de secciones y, al tocar, una sola. */
export class Steps {
  #inside = $state(false);
  /** `first`: lo que se cierra antes de volver a la lista. Dice si cerró algo. */
  #first?: () => boolean;
  constructor(list: boolean, first?: () => boolean) {
    this.#first = first;
    this.#inside = !list;
    $effect(() => {
      if (!this.inside) return;
      phone.leave = this.back;
      return () => (phone.leave = null);
    });
  }
  get inside() {
    return tablet.phone && this.#inside;
  }
  /** Para los estilos; fuera del teléfono no hay pasos. */
  get now() {
    return tablet.phone ? (this.#inside ? 'section' : 'list') : undefined;
  }
  enter = () => this.#go(true);
  back = () => this.#go(!!this.#first?.());
  /** Cada paso empieza por arriba: lo que se desliza es el cuadro entero. */
  #go(inside: boolean) {
    this.#inside = inside;
    if (tablet.phone) void tick().then(() => [...document.querySelectorAll('dialog[open]')].at(-1)?.scrollTo(0, 0));
  }
}

/**
 * Con el teclado abierto, el campo donde se escribe a la vista: al pasar a otro
 * y al empezar a escribir, que puede hacer salir la barra de guardar.
 */
function onField(e: Event) {
  const field = e.target;
  if (!(field instanceof HTMLElement) || !field.closest('dialog')) return;
  if (!field.matches('input, textarea') || !('keyboard' in document.documentElement.dataset)) return;
  requestAnimationFrame(() => field.scrollIntoView({ block: 'nearest' }));
}

/** Si algo de esto falla, nadie se queda sin entrar: sigue con el aspecto de tableta. */
export function phoneFailed(error: unknown) {
  console.error('aspecto de teléfono', error);
  app.opensChannel = true;
  delete document.documentElement.dataset.screen;
  withoutPhone();
}

/** Mientras se ve como teléfono. Devuelve cómo dejarlo. */
export function startPhone(): () => void {
  app.opensChannel = false;
  const saved = history.state?.friendzz as Spot[] | undefined;
  const v = app.view;
  if (saved?.length && v.kind === 'home') {
    phone.path = saved;
    visit(saved[saved.length - 1]);
  } else if (v.kind !== 'home') phone.root = v.kind === 'dm' ? 'messages' : 'servers';
  addEventListener('popstate', onPop);
  addEventListener('pointerdown', onPointerDown, true);
  addEventListener('click', onClick, true);
  addEventListener('focusin', onField);
  addEventListener('input', onField);
  const seen = new MutationObserver(watch);
  seen.observe(document.body, { childList: true, subtree: true, attributeFilter: ['open'] });
  watch();
  const stop = $effect.root(() => {
    $effect(() => {
      void [here(), app.entering];
      untrack(sync);
    });
    $effect(() => {
      document.documentElement.dataset.screen = phone.screen;
    });
  });
  return () => {
    stop();
    seen.disconnect();
    removeEventListener('popstate', onPop);
    removeEventListener('pointerdown', onPointerDown, true);
    removeEventListener('click', onClick, true);
    removeEventListener('focusin', onField);
    removeEventListener('input', onField);
    clearTimeout(moving);
    moving = undefined;
    delete document.documentElement.dataset.screen;
    app.opensChannel = true;
    // Un plegable recién abierto: ahí el hueco del chat no puede quedar vacío.
    const first = app.channels.find((c) => c.kind === 'text');
    if (app.view.kind === 'server' && !app.view.channel && first) void app.openChannel(first.id);
  };
}

/**
 * La letra grande del sistema. Safari la da en la letra del propio iPhone, y
 * Chrome en una variable; donde no hay ninguna de las dos, decide el navegador.
 */
export function followLetterSize() {
  const probe = document.createElement('span');
  probe.style.cssText = 'position:absolute;visibility:hidden;width:calc(100px * env(preferred-text-scale, 0))';
  document.body.append(probe);
  let scale = probe.offsetWidth / 100;
  if (!scale && CSS.supports('font', '-apple-system-body')) {
    probe.style.font = '-apple-system-body';
    scale = parseFloat(getComputedStyle(probe).fontSize) / 17;
  }
  probe.remove();
  const root = document.documentElement.style;
  if (!scale) return root.removeProperty('--letter');
  // Más allá, una palabra larga ya no cabe a lo ancho.
  root.setProperty('--letter', String(Math.min(1.6, Math.max(0.9, scale))));
  root.setProperty('-webkit-text-size-adjust', '100%');
  root.setProperty('text-size-adjust', '100%');
}
