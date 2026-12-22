// Grabar un mensaje de audio. Se graba uno a la vez en toda la página, y cada
// grabación recuerda la conversación en la que empezó: solo puede acabar ahí.
//
// Si algo la corta (cambiar de chat, entrar en una llamada, llegar al máximo…)
// el micrófono se suelta en el acto y lo grabado queda entre los archivos
// preparados de su conversación, como cualquier otro: se envía o se quita, pero
// nunca sale solo.

import { drafts, placeKey, type Place } from './drafts.svelte';
import { AUDIO_TYPES, rejection, send, stage, type Staged } from './files.svelte';
import { t } from './i18n.svelte';
import { app, message as errorText } from './state.svelte';
import { stopPlaying } from './audioPlayer.svelte';
import { audioOpen, onAudioOpen } from './web/audio';
import type { Message } from './api';

/** Lo más que dura un audio, en minutos y en segundos. A 32 kbps son 2,4 MB. */
const MAX_MINUTES = 10;
const MAX_SECONDS = MAX_MINUTES * 60;
/** Desde cuándo se avisa de que se acaba. */
const WARN_SECONDS = 60;
/** Menos que esto es una pulsación sin querer. */
const MIN_SECONDS = 1;
const BITRATE = 32_000;

/** Por orden de preferencia; el último par es para Safari. */
const FORMATS = [
  'audio/webm;codecs=opus',
  'audio/webm',
  'audio/ogg;codecs=opus',
  'audio/mp4;codecs=mp4a.40.2',
  'audio/mp4',
];
const EXTENSIONS: Record<string, string> = {
  'audio/webm': 'webm',
  'audio/ogg': 'ogg',
  'audio/mp4': 'm4a',
};

/** Una grabación en marcha. */
interface Take {
  place: Place;
  stream: MediaStream;
  recorder: MediaRecorder;
  chunks: Blob[];
  started: number;
  timer: ReturnType<typeof setInterval>;
  meter: { ctx: AudioContext; read: () => number } | null;
  /** El navegador ya ha entregado todo lo grabado. */
  stopped: Promise<void>;
}

const release = (stream: MediaStream) => stream.getTracks().forEach((track) => track.stop());

/** Por qué no se pudo abrir el micrófono y cómo arreglarlo. */
function micProblem(e: unknown): string {
  const name = e instanceof DOMException ? e.name : '';
  const hint =
    name === 'NotAllowedError' || name === 'SecurityError'
      ? t('Dale permiso en el icono que hay junto a la dirección de la página y vuelve a probar.')
      : name === 'NotFoundError'
        ? t('Conecta uno y vuelve a probar.')
        : t('Puede que lo esté usando otro programa: ciérralo y vuelve a probar.');
  return `${t('No se pudo abrir el micrófono')}. ${hint}`;
}

/** Mide lo fuerte que se oye. Si no se puede, se graba igual. */
function listen(stream: MediaStream): Take['meter'] {
  try {
    const ctx = new AudioContext();
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 1024;
    ctx.createMediaStreamSource(stream).connect(analyser);
    if (ctx.state === 'suspended') void ctx.resume().catch(() => {});
    const wave = new Float32Array(analyser.fftSize);
    const read = () => {
      analyser.getFloatTimeDomainData(wave);
      let sum = 0;
      for (const v of wave) sum += v * v;
      // La raíz acerca lo que marca a lo que se percibe.
      return Math.min(1, Math.sqrt(Math.sqrt(sum / wave.length)) * 2.2);
    };
    return { ctx, read };
  } catch {
    return null;
  }
}

class VoiceNote {
  phase = $state<'idle' | 'asking' | 'recording' | 'sending'>('idle');
  /** La conversación en la que se graba (ver `placeKey`). */
  key = $state<string | null>(null);
  seconds = $state(0);
  /** Nivel de la voz, de 0 a 1. */
  level = $state(0);

  /** Queda poco para el máximo. */
  ending = $derived(this.phase === 'recording' && this.seconds >= MAX_SECONDS - WARN_SECONDS);
  left = $derived(Math.max(0, MAX_SECONDS - this.seconds));
  long = $derived(this.seconds >= MIN_SECONDS);

  #take: Take | null = null;
  /** Cambia al empezar o dejar una grabación: lo que se pidió antes ya no vale. */
  #turn = 0;
  #receivers = new Set<(key: string, item: Staged) => void>();

  constructor() {
    // Al recargar o cerrar, lo grabado se perdería: que el navegador pregunte.
    addEventListener('beforeunload', (e) => {
      if (this.phase === 'recording' || this.phase === 'sending') e.preventDefault();
    });
    addEventListener('pagehide', () => this.cancel());
    // Una llamada o la prueba del micrófono se lo quedan.
    onAudioOpen(() => this.interrupt());
  }

  /** Avisa de cada audio que queda preparado sin enviar. Devuelve cómo dejarlo. */
  onstash(receiver: (key: string, item: Staged) => void): () => void {
    this.#receivers.add(receiver);
    return () => this.#receivers.delete(receiver);
  }

  /** Pide el micrófono y empieza. Si no se puede, falla con el motivo ya traducido. */
  async start(place: Place) {
    if (this.phase !== 'idle') return;
    if (app.voice.current || audioOpen()) {
      throw new Error(t('Sal de la llamada para grabar un audio.'));
    }
    const format =
      typeof MediaRecorder === 'undefined'
        ? undefined
        : FORMATS.find((f) => MediaRecorder.isTypeSupported(f));
    if (!format || !navigator.mediaDevices?.getUserMedia) {
      throw new Error(t('Este navegador no puede grabar audios. Prueba con Chrome o Edge.'));
    }

    const turn = ++this.#turn;
    this.phase = 'asking';
    this.key = placeKey(place);
    this.seconds = this.level = 0;
    stopPlaying();
    // El aviso de un intento fallido taparía la barra de grabar.
    if (app.toast?.kind === 'error') app.toast = null;

    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          channelCount: 1,
        },
      });
    } catch (e) {
      // Si ya se había cancelado, el motivo no le importa a nadie.
      if (turn !== this.#turn) return;
      this.#reset();
      console.warn('micrófono:', e);
      throw new Error(micProblem(e));
    }
    if (turn !== this.#turn) return release(stream);

    try {
      this.#record(place, stream, format);
    } catch (e) {
      release(stream);
      this.#reset();
      console.warn('grabación:', e);
      throw new Error(t('Este navegador no puede grabar audios. Prueba con Chrome o Edge.'));
    }
  }

  #record(place: Place, stream: MediaStream, format: string) {
    const recorder = new MediaRecorder(stream, { mimeType: format, audioBitsPerSecond: BITRATE });
    const chunks: Blob[] = [];
    const stopped = new Promise<void>((resolve) => {
      recorder.addEventListener('stop', () => resolve(), { once: true });
    });
    recorder.addEventListener('dataavailable', (e) => {
      if (e.data.size > 0) chunks.push(e.data);
      // En segundo plano el reloj va a saltos; esto sigue llegando.
      if (this.#take === take) this.#tick();
    });
    // Se desconectó el micrófono, o se le quitó el permiso.
    const cut = () => {
      if (this.#take === take) this.interrupt();
    };
    recorder.addEventListener('error', cut);
    stream.getAudioTracks()[0]?.addEventListener('ended', cut);
    recorder.start(1000);
    const take: Take = {
      place,
      stream,
      recorder,
      chunks,
      started: performance.now(),
      timer: setInterval(() => this.#tick(), 100),
      meter: listen(stream),
      stopped,
    };
    this.#take = take;
    this.phase = 'recording';
  }

  #tick() {
    const take = this.#take;
    if (!take || this.phase !== 'recording') return;
    this.seconds = Math.min(MAX_SECONDS, (performance.now() - take.started) / 1000);
    this.level = take.meter?.read() ?? 0;
    if (this.seconds >= MAX_SECONDS) this.interrupt(true);
  }

  #reset() {
    this.#turn++;
    this.#take = null;
    this.phase = 'idle';
    this.key = null;
    this.seconds = this.level = 0;
  }

  /** Suelta el micrófono al momento. Lo grabado puede tardar un poco más. */
  #stop(take: Take) {
    clearInterval(take.timer);
    if (take.recorder.state !== 'inactive') take.recorder.stop();
    release(take.stream);
    void take.meter?.ctx.close().catch(() => {});
  }

  /** Lo grabado, como un archivo listo para enviar. */
  async #file(take: Take): Promise<Staged> {
    await take.stopped;
    // Sin los códecs detrás: así es uno de los tipos que se reproducen.
    const given = (take.recorder.mimeType || take.chunks[0]?.type || '').split(';')[0].trim();
    const type = AUDIO_TYPES.includes(given) ? given : 'audio/webm';
    const name = `${t('Mensaje de audio')}.${EXTENSIONS[type] ?? 'webm'}`;
    return stage(new File(take.chunks, name, { type }));
  }

  /** Deja de grabar y tira lo grabado. */
  cancel() {
    if (this.phase !== 'asking' && this.phase !== 'recording') return;
    const take = this.#take;
    this.#reset();
    if (take) this.#stop(take);
  }

  /** Deja de grabar sin que nadie lo pida: lo grabado queda preparado, no se envía. */
  interrupt(full = false) {
    const take = this.#take;
    if (this.phase !== 'recording' || !take || !this.long) return this.cancel();
    this.#reset();
    this.#stop(take);
    this.#file(take).then(
      (item) => {
        if (item.file.size === 0) return;
        this.#stash(take.place, item, null);
        app.notify(
          full
            ? t('Has llegado al máximo de {n} minutos. El audio está listo para enviar.', {
                n: MAX_MINUTES,
              })
            : t('La grabación se ha parado. El audio está preparado en su conversación, sin enviar.'),
        );
      },
      (e) => app.notify(errorText(e), 'error'),
    );
  }

  /** Lo deja entre los archivos preparados de su conversación, esté abierta o no. */
  #stash(place: Place, item: Staged, reply: Message | null) {
    const old = drafts.get(place);
    const quoted = old?.replyTo ? old : { replyTo: reply?.id ?? null, reply };
    drafts.put(
      place,
      {
        text: old?.text ?? '',
        replyTo: quoted.replyTo,
        reply: quoted.reply,
        files: [...(old?.files ?? []), item],
      },
      old?.caret ?? 0,
    );
    for (const receive of this.#receivers) receive(placeKey(place), item);
  }

  /**
   * Termina y envía, siempre a la conversación en la que se empezó aunque ya
   * se esté en otra. Si falla, el audio queda preparado para reintentarlo.
   */
  async send(reply: Message | null, limit: number) {
    const take = this.#take;
    if (this.phase !== 'recording' || !take) return;
    this.phase = 'sending';
    this.level = 0;
    const { place } = take;
    let item: Staged | null = null;
    try {
      this.#stop(take);
      item = await this.#file(take);
      const problem = rejection(item.file, limit);
      if (problem) throw new Error(problem);
      await send(
        { chat: place.chat, channel: place.channel ?? undefined },
        item,
        '',
        reply?.id,
        () => {},
        new AbortController().signal,
        place.thread ?? undefined,
      );
    } catch (e) {
      if (item && item.file.size > 0) this.#stash(place, item, reply);
      app.notify(errorText(e), 'error');
    } finally {
      this.#reset();
    }
  }
}

export const voiceNote = new VoiceNote();
