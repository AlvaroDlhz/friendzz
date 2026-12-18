// Vídeo de la llamada: recibe del nodo las imágenes comprimidas de cada
// persona (también las de mi cámara), las descomprime y las pinta en su
// recuadro. Cada uno puede traer dos vídeos: su cámara y su pantalla.

import { t } from './i18n.svelte';
import { Channel, invoke } from '@tauri-apps/api/core';
import { devBase, inTauri, inWeb } from './api';
import { webVideo } from './web/client';

const FLAG_KEY = 1;
const FLAG_END = 2;
const FLAG_SCREEN = 4;
/** Cabecera de cada imagen: quién (32), marcas, número, ancho y alto. */
const HEAD = 32 + 1 + 4 + 2 + 2;
/** Imágenes adelantadas que se guardan esperando a la que falta. */
const MAX_HELD = 20;
/** Con más imágenes que estas sin descomprimir, se salta a la próxima completa. */
const MAX_QUEUE = 12;

interface Incoming {
  seq: number;
  key: boolean;
  data: Uint8Array;
}

/** El vídeo de una persona. */
class Feed {
  canvas: HTMLCanvasElement | null = null;
  #decoder: VideoDecoder | null = null;
  /** Cómo se le dan las imágenes al descompresor: tal cual o reempaquetadas. */
  #packed = false;
  /** Número de la imagen que toca; `null` espera una completa. */
  #next: number | null = null;
  #held = new Map<number, Incoming>();
  /** La última imagen pintada, para repetirla al cambiar de recuadro. */
  #last: ImageBitmap | null = null;
  #stamp = 0;
  #width = 0;
  #height = 0;

  constructor(
    private onfail: (reason: string) => void,
    private onsize: (ratio: number) => void,
  ) {}

  push(frame: Incoming) {
    if (frame.key) {
      this.#held.clear();
      this.#next = frame.seq;
    }
    if (this.#next === null || frame.seq < this.#next) return;
    if (frame.seq > this.#next) {
      // Se adelantó: espera a las que faltan, pero no para siempre.
      this.#held.set(frame.seq, frame);
      if (this.#held.size > MAX_HELD) this.#wait();
      return;
    }
    let current: Incoming | undefined = frame;
    while (current) {
      this.#decode(current);
      if (this.#next === null) return;
      this.#next = (this.#next + 1) >>> 0;
      current = this.#held.get(this.#next);
      if (current) this.#held.delete(this.#next);
    }
  }

  /** Deja de descomprimir hasta la próxima imagen completa. */
  #wait() {
    this.#held.clear();
    this.#next = null;
  }

  #decode(frame: Incoming) {
    if (typeof VideoDecoder === 'undefined') {
      this.onfail(t('Este equipo no puede mostrar vídeo.'));
      return this.#wait();
    }
    if (this.#decoder && this.#decoder.decodeQueueSize > MAX_QUEUE && !frame.key) {
      return this.#wait();
    }
    try {
      if (frame.key && (!this.#decoder || this.#decoder.state !== 'configured')) {
        this.#open(frame.data);
      }
      if (!this.#decoder || this.#decoder.state !== 'configured') return this.#wait();
      this.#decoder.decode(
        new EncodedVideoChunk({
          type: frame.key ? 'key' : 'delta',
          timestamp: this.#stamp++ * 1000,
          data: this.#packed ? lengthPrefixed(frame.data) : frame.data,
        }),
      );
    } catch {
      this.#failed();
    }
  }

  #open(key: Uint8Array) {
    const params = parameterSets(key);
    const codec = params ? codecName(params.sps) : 'avc1.640032';
    const config: VideoDecoderConfig = { codec, optimizeForLatency: true };
    if (this.#packed) {
      if (!params) throw new Error('sin parámetros');
      config.description = description(params.sps, params.pps);
    }
    const decoder = new VideoDecoder({
      output: (image) => this.#paint(image),
      error: () => {
        if (this.#decoder === decoder) this.#failed();
      },
    });
    decoder.configure(config);
    this.#decoder = decoder;
  }

  /** El descompresor no pudo: se prueba la otra forma de darle las imágenes. */
  #failed() {
    this.#close();
    this.#wait();
    if (this.#packed) this.onfail(t('Este equipo no puede mostrar este vídeo.'));
    else this.#packed = true;
  }

  #paint(image: VideoFrame) {
    const canvas = this.canvas;
    if (image.displayWidth !== this.#width || image.displayHeight !== this.#height) {
      this.#width = image.displayWidth;
      this.#height = image.displayHeight;
      if (this.#height > 0) this.onsize(this.#width / this.#height);
    }
    if (canvas) draw(canvas, image, image.displayWidth, image.displayHeight);
    // Se guarda una copia por si el recuadro cambia antes de la siguiente.
    createImageBitmap(image).then(
      (copy) => {
        this.#last?.close();
        this.#last = copy;
      },
      () => {},
    );
    image.close();
  }

  attach(canvas: HTMLCanvasElement | null) {
    this.canvas = canvas;
    if (canvas && this.#last) draw(canvas, this.#last, this.#last.width, this.#last.height);
  }

  #close() {
    try {
      if (this.#decoder && this.#decoder.state !== 'closed') this.#decoder.close();
    } catch {
      // Ya estaba cerrado.
    }
    this.#decoder = null;
  }

  end() {
    this.#close();
    this.#last?.close();
    this.#last = null;
    this.canvas = null;
  }
}

function draw(canvas: HTMLCanvasElement, image: CanvasImageSource, width: number, height: number) {
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  canvas.getContext('2d')?.drawImage(image, 0, 0, width, height);
}

/** Trozos de una imagen H.264 separados por sus marcas de inicio. */
function units(data: Uint8Array): Uint8Array[] {
  const out: Uint8Array[] = [];
  let start = -1;
  let i = 0;
  while (i + 2 < data.length) {
    if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1) {
      if (start >= 0) {
        let end = i;
        while (end > start && data[end - 1] === 0) end--;
        out.push(data.subarray(start, end));
      }
      start = i + 3;
      i += 3;
    } else {
      i++;
    }
  }
  if (start >= 0 && start < data.length) out.push(data.subarray(start));
  return out;
}

function parameterSets(key: Uint8Array): { sps: Uint8Array; pps: Uint8Array } | null {
  let sps: Uint8Array | null = null;
  let pps: Uint8Array | null = null;
  for (const unit of units(key)) {
    const kind = unit[0] & 0x1f;
    if (kind === 7) sps ??= unit;
    else if (kind === 8) pps ??= unit;
  }
  return sps && pps && sps.length >= 4 ? { sps, pps } : null;
}

function codecName(sps: Uint8Array): string {
  const hex = (n: number) => n.toString(16).padStart(2, '0');
  return `avc1.${hex(sps[1])}${hex(sps[2])}${hex(sps[3])}`;
}

/** Los parámetros del vídeo como los pide el formato empaquetado. */
function description(sps: Uint8Array, pps: Uint8Array): Uint8Array {
  const out = new Uint8Array(11 + sps.length + pps.length);
  out.set([1, sps[1], sps[2], sps[3], 0xff, 0xe1, sps.length >> 8, sps.length & 0xff]);
  out.set(sps, 8);
  out.set([1, pps.length >> 8, pps.length & 0xff], 8 + sps.length);
  out.set(pps, 11 + sps.length);
  return out;
}

/** La misma imagen con cada trozo precedido de su tamaño en vez de una marca. */
function lengthPrefixed(data: Uint8Array): Uint8Array {
  const parts = units(data).filter((u) => {
    const kind = u[0] & 0x1f;
    return kind !== 7 && kind !== 8 && kind !== 9;
  });
  const out = new Uint8Array(parts.reduce((n, p) => n + 4 + p.length, 0));
  let at = 0;
  for (const part of parts) {
    new DataView(out.buffer).setUint32(at, part.length);
    out.set(part, at + 4);
    at += 4 + part.length;
  }
  return out;
}

/** Con qué nombre se guarda la pantalla que comparte alguien. */
export const screenKey = (peer: string) => `${peer}:screen`;

const hex = (bytes: Uint8Array) => [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');

class CallVideo {
  /** Quién tiene la cámara encendida, por orden de llegada. */
  peers = $state<string[]>([]);
  /** Quién comparte su pantalla (sin contarme a mí), por orden de llegada. */
  screens = $state<string[]>([]);
  /** Por qué no se ve el vídeo de alguien, si falla. Las pantallas, por su [`screenKey`]. */
  problems = $state<Record<string, string>>({});
  /** Proporción (ancho entre alto) de la imagen de cada persona o pantalla. */
  ratios = $state<Record<string, number>>({});
  #feeds = new Map<string, Feed>();
  #started = false;
  /** Corta la conexión de desarrollo cuando este módulo se sustituye. */
  #stop = new AbortController();

  /** Empieza a recibir. Se llama una vez, al arrancar la interfaz. */
  start() {
    if (this.#started) return;
    this.#started = true;
    if (inTauri) {
      const channel = new Channel<ArrayBuffer>();
      channel.onmessage = (data) => this.#record(new Uint8Array(data));
      void invoke('video_watch', { onFrame: channel });
    } else if (inWeb) {
      // En el navegador las da el nodo del worker.
      webVideo((data) => this.#record(data));
    } else {
      void this.#stream();
    }
  }

  /** En desarrollo llega por una conexión que no se cierra. */
  async #stream() {
    const signal = this.#stop.signal;
    while (!signal.aborted) {
      try {
        const res = await fetch(`${devBase}/video`, { signal });
        const reader = res.body!.getReader();
        let buffer = new Uint8Array(0);
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          const joined = new Uint8Array(buffer.length + value.length);
          joined.set(buffer);
          joined.set(value, buffer.length);
          buffer = joined;
          for (;;) {
            if (buffer.length < 4) break;
            const size = new DataView(buffer.buffer, buffer.byteOffset).getUint32(0, true);
            if (buffer.length < 4 + size) break;
            this.#record(buffer.slice(4, 4 + size));
            buffer = buffer.subarray(4 + size);
          }
        }
      } catch {
        // El nodo no está: se reintenta.
      }
      this.#clear();
      await new Promise((r) => setTimeout(r, 2000));
    }
  }

  #record(record: Uint8Array) {
    if (record.length < HEAD) return;
    const peer = hex(record.subarray(0, 32));
    const flags = record[32];
    const screen = (flags & FLAG_SCREEN) !== 0;
    const key = screen ? screenKey(peer) : peer;
    if (flags & FLAG_END) return this.#end(key);
    let feed = this.#feeds.get(key);
    if (!feed) {
      feed = new Feed(
        (reason) => {
          if (this.problems[key] !== reason) this.problems[key] = reason;
        },
        (ratio) => (this.ratios[key] = ratio),
      );
      this.#feeds.set(key, feed);
      (screen ? this.screens : this.peers).push(peer);
    }
    feed.push({
      seq: new DataView(record.buffer, record.byteOffset).getUint32(33, true),
      key: (flags & FLAG_KEY) !== 0,
      data: record.subarray(HEAD),
    });
  }

  #end(key: string) {
    this.#feeds.get(key)?.end();
    this.#feeds.delete(key);
    this.peers = this.peers.filter((p) => p !== key);
    this.screens = this.screens.filter((p) => screenKey(p) !== key);
    delete this.problems[key];
    delete this.ratios[key];
  }

  #clear() {
    for (const key of [...this.#feeds.keys()]) this.#end(key);
  }

  /** Deja de recibir: solo hace falta al sustituir el módulo en desarrollo. */
  stop() {
    this.#stop.abort();
    this.#clear();
  }

  /** Une un recuadro con el vídeo de una persona, o con su pantalla por su [`screenKey`]. */
  attach(key: string, canvas: HTMLCanvasElement | null) {
    this.#feeds.get(key)?.attach(canvas);
  }
}

export const callVideo = new CallVideo();

import.meta.hot?.dispose(() => callVideo.stop());
