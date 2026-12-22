// Reproducir los audios del chat. Suena uno cada vez: al empezar otro, el que
// sonaba se queda en pausa por donde iba.
//
// El archivo lo ha enviado cualquiera: solo llega aquí si su tipo está en la
// lista corta de `files.svelte.ts`, y solo se le da a un <audio>.

import type { FileInfo } from './api';
import { readBlob } from './files.svelte';

const SPEEDS = [1, 1.5, 2];
/** Un día, en segundos: en los 50 MB que se reproducen no cabe más. */
const MAX_DURATION = 24 * 3600;
/** La velocidad elegida vale para todos. */
export const speed = $state({ value: 1 });

/** El último que se pidió oír. */
let current: Player | null = null;

export function nextSpeed() {
  speed.value = SPEEDS[(SPEEDS.indexOf(speed.value) + 1) % SPEEDS.length];
  current?.applySpeed();
}

export function stopPlaying() {
  current?.pause();
  current = null;
}

/** Espera a que `el` avise de algo; `false` si no llega a tiempo. */
function until(el: HTMLAudioElement, event: string, ok: () => boolean, ms: number): Promise<boolean> {
  return new Promise((resolve) => {
    const finish = (value: boolean) => {
      clearTimeout(timer);
      el.removeEventListener(event, check);
      resolve(value);
    };
    const check = () => {
      if (ok()) finish(true);
    };
    const timer = setTimeout(() => finish(ok()), ms);
    el.addEventListener(event, check);
  });
}

interface Opened {
  el: HTMLAudioElement;
  url: string;
}

/** Abre un audio sin que suene y averigua cuánto dura; `null` si no se puede reproducir. */
export async function openAudio(blob: Blob): Promise<Opened | null> {
  const el = new Audio();
  const url = URL.createObjectURL(blob);
  const readable = await new Promise<boolean>((resolve) => {
    el.onloadedmetadata = () => resolve(true);
    el.onerror = () => resolve(false);
    el.preload = 'auto';
    el.src = url;
  });
  if (readable && !Number.isFinite(el.duration)) {
    // Lo que graba el navegador no dice cuánto dura: se sabe al llegar al
    // final. Se salta allí, en silencio, y se vuelve.
    const known = () => Number.isFinite(el.duration);
    el.currentTime = Number.MAX_SAFE_INTEGER;
    await until(el, 'durationchange', known, 3000);
    el.currentTime = 0;
    await until(el, 'seeked', () => !el.seeking && el.currentTime === 0, 1000);
  }
  if (readable && !el.error) return { el, url };
  releaseAudio({ el, url });
  return null;
}

/** En segundos. La dice el archivo: si es absurda, como si no se supiera. */
export const readDuration = (el: HTMLAudioElement): number | null =>
  el.duration > 0 && el.duration < MAX_DURATION ? el.duration : null;

/** Lo calla y suelta su memoria. */
export function releaseAudio({ el, url }: Opened) {
  el.onloadedmetadata = el.onerror = el.onpause = el.ontimeupdate = el.ondurationchange = null;
  el.pause();
  el.removeAttribute('src');
  el.load();
  URL.revokeObjectURL(url);
}

export class Player {
  playing = $state(false);
  loading = $state(false);
  time = $state(0);
  /** En segundos; `null` si aún no se sabe. Nunca es infinita. */
  duration = $state<number | null>(null);
  /** Este navegador no puede con él. */
  broken = $state(false);

  #el: HTMLAudioElement | null = null;
  #url: string | null = null;
  #closed = false;

  /** Falla solo si no se puede leer el archivo; si no suena, queda `broken`. */
  async play(file: FileInfo) {
    if (this.loading || this.broken || this.#closed) return;
    if (current !== this) current?.pause();
    current = this;
    if (!this.#el) {
      this.loading = true;
      try {
        await this.#open(file);
      } finally {
        this.loading = false;
      }
    }
    // Mientras se abría se ha pedido otro, o se ha salido del chat.
    if (this.#closed || this.broken || current !== this || !this.#el) return;
    this.applySpeed();
    try {
      await this.#el.play();
    } catch (e) {
      // Que se pause antes de empezar, o que el navegador no deje, no es un fallo.
      if (e instanceof DOMException && e.name === 'NotSupportedError') this.broken = true;
    }
  }

  async #open(file: FileInfo) {
    const blob = await readBlob(file);
    if (this.#closed) return;
    const opened = await openAudio(blob);
    if (this.#closed) {
      if (opened) releaseAudio(opened);
      return;
    }
    if (!opened) {
      this.broken = true;
      return;
    }
    const { el } = opened;
    this.#url = opened.url;

    const measure = () => (this.duration = readDuration(el));
    measure();
    // Se eligió por dónde empezar antes de abrirlo.
    if (this.time > 0) el.currentTime = this.time;
    el.ondurationchange = measure;
    el.ontimeupdate = () => (this.time = el.currentTime);
    el.onplay = () => (this.playing = true);
    el.onpause = () => (this.playing = false);
    el.onended = () => {
      this.playing = false;
      el.currentTime = 0;
      this.time = 0;
    };
    el.onerror = () => {
      this.playing = false;
      this.broken = true;
    };
    this.#el = el;
  }

  pause() {
    this.#el?.pause();
  }

  /** Sin abrir aún, se queda apuntado para cuando suene. */
  seek(to: number) {
    if (this.#el) this.#el.currentTime = to;
    this.time = to;
  }

  applySpeed() {
    if (!this.#el) return;
    this.#el.defaultPlaybackRate = this.#el.playbackRate = speed.value;
  }

  /** Para siempre: calla y suelta la memoria. */
  close() {
    this.#closed = true;
    if (current === this) current = null;
    const el = this.#el;
    this.#el = null;
    if (el && this.#url) releaseAudio({ el, url: this.#url });
  }
}
