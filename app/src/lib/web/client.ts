// La página habla con el nodo del navegador (ver `worker.ts`) como si
// fuera el de escritorio: órdenes que devuelven una promesa y eventos.

import { startAudio, stopAudio } from './audio';
import { capturing, startCapture, stopCapture, type SendFrame } from './capture';
import type { FromWorker, ToWorker } from './worker';

type Pending = { resolve: (v: any) => void; reject: (e: Error) => void };

export interface FileChunk {
  status: number;
  mime: string;
  size: number;
  from: number;
  to: number;
  body: Uint8Array;
}

let worker: Worker | null = null;
let ready: Promise<void> | null = null;
/** Lo que dijo el navegador si el nodo no pudo arrancar. */
export let failDetail = '';
let nextId = 1;
const pending = new Map<number, Pending>();
const listeners: ((data: string) => void)[] = [];
const videoListeners: ((data: Uint8Array) => void)[] = [];

function boot(): Promise<void> {
  if (ready) return ready;
  // Que el sitio no borre los datos por su cuenta cuando falte espacio.
  void navigator.storage?.persist?.().catch(() => {});
  const network = new URLSearchParams(location.search).get('red') === 'local' ? 'local' : 'public';
  worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: network });
  ready = new Promise((resolve, reject) => {
    worker!.onmessage = (e: MessageEvent<FromWorker>) => {
      const msg = e.data;
      switch (msg.kind) {
        case 'ready':
          resolve();
          break;
        case 'failed':
          failDetail = msg.detail ?? '';
          reject(new Error(msg.error));
          break;
        case 'video':
          for (const l of videoListeners) l(msg.data);
          break;
        case 'event':
          // El nodo también sale de una llamada por su cuenta (lo echan,
          // borran el servidor…): entonces sobra el micrófono.
          if (msg.data === '{"type":"voice"}') {
            void releaseAudio();
            void releaseCapture();
          }
          for (const l of listeners) l(msg.data);
          break;
        case 'result':
        case 'file': {
          const p = pending.get(msg.id);
          if (!p) break;
          pending.delete(msg.id);
          if (msg.ok) p.resolve(msg);
          else p.reject(new Error(msg.error));
          break;
        }
      }
    };
    worker!.onerror = (e) => reject(new Error(e.message || 'el nodo no pudo arrancar'));
  });
  // Sin el service worker los adjuntos no se ven, pero lo demás funciona.
  ready = Promise.all([ready, serveFiles().catch(() => {})]).then(() => {});
  return ready;
}

function send<T>(msg: Omit<ToWorker, 'id'>, transfer: Transferable[] = []): Promise<T> {
  const id = nextId++;
  return boot().then(
    () =>
      new Promise<T>((resolve, reject) => {
        pending.set(id, { resolve, reject });
        worker!.postMessage({ ...msg, id }, transfer);
      }),
  );
}

async function rawCall<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  const res = await send<{ value: string }>({ kind: 'call', cmd, args } as Omit<ToWorker, 'id'>);
  return JSON.parse(res.value) as T;
}

export async function webCall<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  // La pantalla la elige el navegador con su propia ventana.
  if (cmd === 'screens') return [] as T;
  if (cmd === 'videoSet' || cmd === 'screenSet') return setCapture<T>(cmd, args);
  // El micrófono y los altavoces los abre la página (ver `audio.ts`), antes
  // de que el nodo los pida, y los cierra cuando ya nadie los usa.
  if (cmd === 'voiceJoin' || (cmd === 'micTest' && args.on)) {
    await boot();
    audioTurns++;
    joining++;
    let failed = false;
    try {
      await startAudio(connectAudio);
      if (cmd === 'micTest') testing = true;
      return await rawCall<T>(cmd, args);
    } catch (e) {
      if (cmd === 'micTest') testing = false;
      failed = true;
      throw e;
    } finally {
      joining--;
      if (failed) void releaseAudio();
    }
  }
  const value = await rawCall<T>(cmd, args);
  if (cmd === 'micTest') testing = false;
  if (cmd === 'voiceLeave' || cmd === 'micTest') void releaseAudio();
  return value;
}

/** Si se está probando el micrófono (fuera de una llamada). */
let testing = false;
/** Entradas en curso, y cuántas ha habido: no se cierra el audio que se está abriendo. */
let joining = 0;
let audioTurns = 0;

function connectAudio(port: MessagePort | null, micError: string | null) {
  const msg = { kind: 'audio', id: 0, port, micError } satisfies ToWorker;
  worker!.postMessage(msg, port ? [port] : []);
}

/** Cierra el audio si ni hay llamada ni prueba. */
async function releaseAudio() {
  if (testing || joining > 0) return;
  const before = audioTurns;
  const voice = await rawCall<{ current: unknown }>('voice', {}).catch(() => null);
  if (voice && !voice.current && !testing && joining === 0 && audioTurns === before) {
    await stopAudio(connectAudio);
  }
}

export function webFile(file: string, range: string | null = null): Promise<FileChunk> {
  return send<FileChunk>({ kind: 'file', file, range } as Omit<ToWorker, 'id'>);
}

export function webEvents(handler: (data: string) => void): void {
  listeners.push(handler);
  void boot().catch(() => {});
}

/**
 * Pone en marcha `sw.js`, que da a cada adjunto una dirección
 * (`archivo/<id>`) para `<img>` y `<video>`, y le contesta lo que pida.
 */
async function serveFiles(): Promise<void> {
  const sw = navigator.serviceWorker;
  if (!sw) return;
  sw.addEventListener('message', (e: MessageEvent) => {
    const msg = e.data;
    const port = e.ports[0];
    if (msg?.kind !== 'friendzz-file' || !port) return;
    webFile(msg.id, msg.range).then(
      (f) =>
        port.postMessage(
          { ok: true, status: f.status, mime: f.mime, size: f.size, from: f.from, to: f.to, body: f.body },
          [f.body.buffer],
        ),
      (err) => port.postMessage({ ok: false, error: String(err) }),
    );
  });
  sw.startMessages();
  const base = import.meta.env.BASE_URL;
  const reg = await sw.register(`${base}sw.js`, { scope: base });
  if (sw.controller) return;
  // La primera vez, o tras una recarga forzada, la página aún no está a su
  // cargo: se le pide que la tome y se espera un poco.
  await new Promise<void>((resolve) => {
    sw.addEventListener('controllerchange', () => resolve(), { once: true });
    (reg.active ?? reg.installing ?? reg.waiting)?.postMessage('claim');
    setTimeout(resolve, 3000);
  });
}

/** Las imágenes de vídeo de la llamada, como las da el escritorio. */
export function webVideo(handler: (data: Uint8Array) => void): void {
  videoListeners.push(handler);
  void boot().catch(() => {});
}

const sendFrame: SendFrame = async ({ screen, key, width, height, data }) => {
  const res = await send<{ value: string }>(
    { kind: 'video', screen, key, width, height, data } as Omit<ToWorker, 'id'>,
    [data.buffer],
  );
  return JSON.parse(res.value) as boolean;
};

/**
 * Cuántas veces se ha encendido cada una, y si se está encendiendo: el
 * repaso de `releaseCapture` no ha de cerrar una que acaba de abrirse y de
 * la que el nodo aún no sabe.
 */
const turns = { camera: 0, screen: 0 };
const turning = { camera: false, screen: false };
const which = (screen: boolean) => (screen ? 'screen' : 'camera');

/**
 * Cámara y pantalla: la página las abre (ver `capture.ts`) antes de avisar
 * al nodo, y las cierra después.
 */
async function setCapture<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  const screen = cmd === 'screenSet';
  const kind = which(screen);
  turns[kind]++;
  if (!args.on) {
    const value = await rawCall<T>(cmd, args);
    stopCapture(screen);
    return value;
  }
  await boot();
  turning[kind] = true;
  try {
    const started = await startCapture(screen, sendFrame, () => {
      // Se cortó desde el navegador: el nodo deja de enviarla.
      void rawCall(cmd, { on: false }).catch(() => {});
    });
    if (!started) return null as T;
    try {
      return await rawCall<T>(cmd, args);
    } catch (e) {
      stopCapture(screen);
      throw e;
    }
  } finally {
    turning[kind] = false;
  }
}

/** Si el nodo ya no envía mi cámara o mi pantalla (salí de la llamada…), se cierran. */
async function releaseCapture() {
  if (!capturing(false) && !capturing(true)) return;
  const before = { ...turns };
  const voice = await rawCall<{ current: { video: boolean; screen: boolean } | null }>(
    'voice',
    {},
  ).catch(() => null);
  if (!voice) return;
  for (const screen of [false, true]) {
    const kind = which(screen);
    const on = screen ? voice.current?.screen : voice.current?.video;
    if (!on && !turning[kind] && turns[kind] === before[kind]) stopCapture(screen);
  }
}
