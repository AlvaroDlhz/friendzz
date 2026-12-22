// El nodo de friendzz dentro del navegador. Corre aquí, en un Web Worker,
// porque el almacenamiento privado del sitio (OPFS) con acceso síncrono, que
// usa la base de datos, solo existe en los workers. La página le pide
// órdenes y recibe los eventos por mensajes.

import init, { start, type WebNode } from './pkg/friendzz_web.js';

export type ToWorker =
  | { kind: 'call'; id: number; cmd: string; args: unknown }
  | { kind: 'file'; id: number; file: string; range: string | null }
  /** El audio de la página para las llamadas (ver `audio.ts`); sin puerto, se desconecta. */
  | { kind: 'audio'; id: number; port: MessagePort | null; micError: string | null }
  /** Una imagen de mi cámara o pantalla comprimida por la página (ver `capture.ts`). */
  | {
      kind: 'video';
      id: number;
      screen: boolean;
      key: boolean;
      width: number;
      height: number;
      data: Uint8Array;
    };

export type FromWorker =
  | { kind: 'ready' }
  /** `detail` es lo que dijo el navegador, sin traducir. */
  | { kind: 'failed'; error: string; detail?: string }
  | { kind: 'event'; data: string }
  /** Una imagen de vídeo de la llamada, como la recibe la interfaz del escritorio. */
  | { kind: 'video'; data: Uint8Array }
  | { kind: 'result'; id: number; ok: true; value: string }
  | { kind: 'result'; id: number; ok: false; error: string }
  | {
      kind: 'file';
      id: number;
      ok: true;
      status: number;
      mime: string;
      size: number;
      from: number;
      to: number;
      body: Uint8Array;
    }
  | { kind: 'file'; id: number; ok: false; error: string };

const post = (msg: FromWorker, transfer: Transferable[] = []) =>
  (self as unknown as Worker).postMessage(msg, transfer);

/**
 * La clave que cifra la base. Se crea al primer arranque y se guarda en el
 * IndexedDB del sitio: protege lo mismo que el `db.key` del escritorio, es
 * decir, frente a quien se lleve solo los archivos de la base.
 */
async function dbKey(): Promise<Uint8Array> {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open('friendzz', 1);
    req.onupgradeneeded = () => req.result.createObjectStore('keys');
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
  const get = <T>(r: IDBRequest<T>) =>
    new Promise<T>((resolve, reject) => {
      r.onsuccess = () => resolve(r.result);
      r.onerror = () => reject(r.error);
    });
  const found = await get<Uint8Array | undefined>(
    db.transaction('keys').objectStore('keys').get('db'),
  );
  if (found) return found;
  const key = crypto.getRandomValues(new Uint8Array(32));
  await get(db.transaction('keys', 'readwrite').objectStore('keys').add(key, 'db'));
  return key;
}

let node: WebNode | null = null;
// Órdenes que llegan antes de que el nodo esté listo.
const queue: ToWorker[] = [];

async function handle(msg: ToWorker) {
  if (!node) {
    queue.push(msg);
    return;
  }
  if (msg.kind === 'audio') {
    node.audio(msg.port ?? undefined, msg.micError ?? undefined);
  } else if (msg.kind === 'video') {
    const key = node.video_frame(msg.screen, msg.key, msg.width, msg.height, msg.data);
    post({ kind: 'result', id: msg.id, ok: true, value: JSON.stringify(key) });
  } else if (msg.kind === 'call') {
    try {
      const value = await node.call(msg.cmd, JSON.stringify(msg.args ?? {}));
      post({ kind: 'result', id: msg.id, ok: true, value });
    } catch (e) {
      post({ kind: 'result', id: msg.id, ok: false, error: String(e) });
    }
  } else {
    try {
      const [status, mime, size, from, to, body] = node.file(msg.file, msg.range ?? undefined);
      post(
        { kind: 'file', id: msg.id, ok: true, status, mime, size, from, to, body },
        [body.buffer],
      );
    } catch (e) {
      post({ kind: 'file', id: msg.id, ok: false, error: String(e) });
    }
  }
}

self.onmessage = (e: MessageEvent<ToWorker>) => void handle(e.data);

(async () => {
  try {
    await init();
    // La página elige la red al crear el worker, en su nombre.
    const network = self.name === 'local' ? 'local' : 'public';
    node = await start(
      await dbKey(),
      network,
      (data: string) => post({ kind: 'event', data }),
      (data: Uint8Array) => post({ kind: 'video', data }, [data.buffer]),
    );
    post({ kind: 'ready' });
    for (const msg of queue.splice(0)) void handle(msg);
  } catch (e) {
    // El nodo pone en otra línea lo que dijo el navegador.
    const [error, detail] = String(e).split('\n', 2);
    post({ kind: 'failed', error, detail });
  }
})();
