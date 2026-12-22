// Avisos del sistema y sonidos al llegar un mensaje.
//
// Se avisa de los mensajes directos y de las menciones; de un servidor
// entero solo si así se eligió para él. Nunca de lo mío, ni con el chat a la
// vista, ni en «No molestar». Lo que llega junto (al reconectar, sobre todo)
// se resume en vez de soltar un aviso por mensaje.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { inTauri, type Message } from './api';
import { noticesByWorker } from './device';
import { t, tn } from './i18n.svelte';

const KEY = 'friendzz.notices';
/** Cómo empieza la dirección que abre `sw.js` al pulsar un aviso. */
const OPENED_BY = '#aviso=';
/** Lo que se espera a que termine de llegar una tanda antes de avisar. */
const WAIT_MS = 700;
/** Más viejo que esto, un mensaje es de cuando no estaba: se resume. */
const FRESH_MS = 2 * 60_000;

interface Saved {
  system: boolean;
  sounds: boolean;
  text: boolean;
}

/** Un mensaje que acaba de llegar y de quién se sabe qué. */
export interface Arrival {
  chat: string;
  /** Canal del servidor; ausente en un mensaje directo. */
  channel?: string;
  message: Message;
  /** Me menciona. */
  mention: boolean;
  /** Va dentro de la conversación de este mensaje. */
  thread?: string;
}

/** Lo que este módulo necesita saber del resto de la app. */
export interface Host {
  /** El chat que está en pantalla, como `chat` o `servidor:canal`. */
  open(): string | null;
  /** El mensaje cuya conversación está abierta, si hay alguna. */
  thread(): string | null;
  /** Estoy en «No molestar». */
  quiet(): boolean;
  /** Título del aviso: quién escribe y dónde. */
  title(arrival: Arrival): string;
  /** Abre ese chat, y la conversación de dentro si es de una, al pulsar el aviso. */
  go(chat: string, channel?: string, thread?: string): void;
}

function load(): Saved {
  const saved: Saved = { system: true, sounds: true, text: true };
  try {
    Object.assign(saved, JSON.parse(localStorage.getItem(KEY) ?? '{}'));
  } catch {
    // Sin ajustes guardados valen los de fábrica.
  }
  return saved;
}

/** Lo que se lee de un mensaje en una línea. */
function preview(m: Message): string {
  if (m.poll) return t('Encuesta: {text}', { text: m.text });
  if (m.text) return m.text.replace(/\s+/g, ' ').slice(0, 200);
  if (m.sticker) return t('Sticker');
  const mime = m.file?.mime ?? '';
  if (mime === 'image/gif') return 'GIF';
  if (mime.startsWith('image/')) return t('Imagen');
  if (mime.startsWith('video/')) return t('Vídeo');
  return t('Archivo');
}

class Notices {
  #saved = $state(load());
  /** Cuántas veces se ha pedido permiso: el navegador no avisa de que cambió. */
  #asked = $state(0);
  #host: Host | null = null;
  #queue: Arrival[] = [];
  #timer: ReturnType<typeof setTimeout> | undefined;
  #audio: AudioContext | null = null;

  get system() {
    return this.#saved.system;
  }
  get sounds() {
    return this.#saved.sounds;
  }
  /** Enseñar el texto del mensaje en el aviso. */
  get text() {
    return this.#saved.text;
  }

  set(change: Partial<Saved>) {
    this.#saved = { ...this.#saved, ...change };
    try {
      localStorage.setItem(KEY, JSON.stringify(this.#saved));
    } catch {
      // Sin dónde guardarlo, vale hasta cerrar.
    }
    if (change.system) void this.allow();
  }

  /** Si el sistema deja enseñar avisos; fuera de la app lo decide el navegador. */
  get blocked(): boolean {
    return !inTauri && (!('Notification' in window) || Notification.permission === 'denied');
  }

  /**
   * En iPad y Android el permiso solo se puede pedir al pulsar algo: si falta,
   * Ajustes enseña un botón.
   */
  get askable(): boolean {
    void this.#asked;
    return noticesByWorker && 'Notification' in window && Notification.permission === 'default';
  }

  /** Pide permiso al navegador; la app lo pide sola al primer aviso. */
  async allow(): Promise<void> {
    if (inTauri || !('Notification' in window) || Notification.permission !== 'default') return;
    try {
      await Notification.requestPermission();
    } catch {
      // Sin permiso no hay avisos; los sonidos siguen.
    }
    this.#asked++;
  }

  start(host: Host) {
    this.#host = host;
    if (inTauri) {
      void listen<string>('notice-open', (e) => this.#go(e.payload));
      return;
    }
    // Se pulsó un aviso de los que enseña el service worker (ver `sw.js`).
    navigator.serviceWorker?.addEventListener('message', (e: MessageEvent) => {
      if (e.data?.kind === 'friendzz-notice') this.#go(String(e.data.target));
    });
    // Quizá la página se ha abierto justo por eso: trae el destino en la dirección.
    if (location.hash.startsWith(OPENED_BY)) {
      const target = location.hash.slice(OPENED_BY.length);
      history.replaceState(history.state, '', location.pathname + location.search);
      try {
        this.#go(decodeURIComponent(target));
      } catch {
        // Una dirección cortada solo abre la app.
      }
    }
  }

  #go(target: string) {
    try {
      const { chat, channel, thread } = JSON.parse(target) as {
        chat?: string;
        channel?: string;
        thread?: string;
      };
      if (chat) this.#host?.go(chat, channel, thread);
    } catch {
      // Un aviso sin destino solo trae la ventana al frente.
    }
  }

  /** Apunta un mensaje recién llegado; el aviso sale al terminar la tanda. */
  push(arrival: Arrival) {
    if (arrival.message.mine) return;
    const same = this.#queue.find((a) => a.message.id === arrival.message.id);
    // La mención llega después que su mensaje.
    if (same) same.mention ||= arrival.mention;
    else this.#queue.push(arrival);
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.#flush(), WAIT_MS);
  }

  #flush() {
    const host = this.#host;
    const queue = this.#queue;
    this.#queue = [];
    if (!host || host.quiet()) return;
    const focused = document.hasFocus();
    const open = host.open();
    const key = (a: Arrival) => (a.channel ? `${a.chat}:${a.channel}` : a.chat);
    // Lo de una conversación solo está a la vista con ella abierta.
    const thread = host.thread();
    const items = queue.filter(
      (a) => !(focused && key(a) === open && (a.thread ?? thread) === thread),
    );
    if (items.length === 0) return;

    if (this.sounds) this.#sound(items.some((a) => a.mention));
    // Con la ventana delante basta el sonido: lo nuevo ya se ve marcado.
    if (focused || !this.system) return;

    const now = Date.now();
    const fresh = items.filter((a) => now - a.message.ts < FRESH_MS);
    if (fresh.length === 0) {
      this.#show(
        'friendzz',
        tn(items.length, '{n} mensaje nuevo mientras no estabas', '{n} mensajes nuevos mientras no estabas'),
        'friendzz:catch-up',
        '{}',
      );
      return;
    }
    const chats = new Map<string, Arrival[]>();
    for (const a of fresh) {
      const tag = a.thread ? `${key(a)}#${a.thread}` : key(a);
      const list = chats.get(tag);
      if (list) list.push(a);
      else chats.set(tag, [a]);
    }
    for (const [tag, list] of chats) {
      const last = list[list.length - 1];
      const mention = list.some((a) => a.mention);
      let body = this.text
        ? preview(last.message)
        : mention
          ? t('Te ha mencionado')
          : t('Mensaje nuevo');
      if (list.length > 1) {
        body = `${body}\n${tn(list.length - 1, 'y {n} mensaje más', 'y {n} mensajes más')}`;
      }
      this.#show(
        host.title({ ...last, mention }),
        body,
        tag,
        JSON.stringify({ chat: last.chat, channel: last.channel, thread: last.thread }),
      );
    }
  }

  /** Un aviso de muestra, para comprobar que el sistema los enseña. */
  async test(): Promise<void> {
    await this.allow();
    if (this.sounds) this.#sound(false);
    this.#show('friendzz', t('Así se ven los avisos de friendzz.'), 'friendzz:test', '{}');
  }

  #show(title: string, body: string, tag: string, target: string) {
    if (inTauri) {
      void invoke('notify', { title, body, tag, target }).catch(() => {});
      return;
    }
    if (!('Notification' in window) || Notification.permission !== 'granted') return;
    if (noticesByWorker) {
      void this.#showByWorker(title, body, tag, target);
      return;
    }
    try {
      const notice = new Notification(title, { body, tag });
      notice.onclick = () => {
        window.focus();
        this.#go(target);
        notice.close();
      };
    } catch {
      // Este navegador no deja crearlos desde la página.
      void this.#showByWorker(title, body, tag, target);
    }
  }

  /** El aviso lo enseña el service worker; al pulsarlo, `sw.js` devuelve `target`. */
  async #showByWorker(title: string, body: string, tag: string, target: string): Promise<void> {
    try {
      const reg = await navigator.serviceWorker?.ready;
      await reg?.showNotification(title, { body, tag, data: target });
    } catch {
      // El navegador no los admite aquí.
    }
  }

  /** Una nota corta; dos, la segunda más aguda, si es una mención. */
  #sound(mention: boolean) {
    try {
      const audio = (this.#audio ??= new AudioContext());
      void audio.resume();
      const tone = (freq: number, at: number) => {
        const osc = audio.createOscillator();
        const gain = audio.createGain();
        const start = audio.currentTime + at;
        osc.type = 'sine';
        osc.frequency.value = freq;
        gain.gain.setValueAtTime(0, start);
        gain.gain.linearRampToValueAtTime(0.12, start + 0.015);
        gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.22);
        osc.connect(gain).connect(audio.destination);
        osc.start(start);
        osc.stop(start + 0.24);
      };
      tone(660, 0);
      if (mention) tone(880, 0.13);
    } catch {
      // Sin salida de sonido no se oye nada, y no pasa nada más.
    }
  }
}

export const notices = new Notices();
