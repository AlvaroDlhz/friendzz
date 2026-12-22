// La forma de onda de los audios del chat, calculada en este navegador.
//
// Para verla hay que descomprimir el audio entero, y el archivo lo ha enviado
// cualquiera: solo se hace con los cortos, de uno en uno y contando antes lo que
// llevan dentro, sin fiarse de lo que declaran. Los demás se quedan con una línea.

import type { FileInfo } from './api';
import { realSeconds } from './audioLength';
import { openAudio, readDuration, releaseAudio } from './audioPlayer.svelte';
import { readBlob } from './files.svelte';

/** Cuántas barras tiene. */
export const BARS = 40;
/** Un audio grabado aquí, de 10 minutos, ocupa unos 2,5 MB. */
const MAX_BYTES = 4 * 1024 * 1024;
const MAX_SECONDS = 11 * 60;
/** Para dibujarla sobra calidad: así ocupa seis veces menos en memoria. */
const RATE = 8000;
/** Volumen de una voz muy baja: lo que no llega no se agranda, que es silencio. */
const QUIET = 0.02;

export interface Wave {
  /** Alto de cada barra, de 0 a 1; `null` si solo se sabe cuánto dura. */
  bars: number[] | null;
  duration: number | null;
  /** Este navegador no puede con él. */
  broken: boolean;
}

const known = new Map<string, Wave>();
/** De uno en uno: abrir un chat lleno de audios no debe ocupar el equipo. */
let queue: Promise<unknown> = Promise.resolve();

export const knownWave = (file: FileInfo): Wave | null => known.get(file.id) ?? null;

/**
 * La onda de un audio que ya está en este equipo, o `null` si es demasiado
 * grande o no se pudo leer. `wanted` dice, al llegarle el turno, si sigue
 * haciendo falta.
 */
export function waveOf(file: FileInfo, wanted: () => boolean): Promise<Wave | null> {
  if (file.size > MAX_BYTES) return Promise.resolve(null);
  const next = queue.then(async () => {
    const done = known.get(file.id);
    if (done || !wanted()) return done ?? null;
    const wave = await measure(await readBlob(file));
    known.set(file.id, wave);
    return wave;
  });
  queue = next.catch(() => {});
  return next;
}

async function measure(blob: Blob): Promise<Wave> {
  const opened = await openAudio(blob);
  if (!opened) return { bars: null, duration: null, broken: true };
  const duration = readDuration(opened.el);
  releaseAudio(opened);
  try {
    const data = await blob.arrayBuffer();
    const real = realSeconds(new Uint8Array(data));
    if (real === null || real > MAX_SECONDS) return { bars: null, duration, broken: false };
    const ctx = new OfflineAudioContext(1, 1, RATE);
    const audio = await ctx.decodeAudioData(data);
    return { bars: peaks(audio.getChannelData(0)), duration, broken: false };
  } catch {
    // Suena pero no se deja descomprimir: se queda con la línea.
    return { bars: null, duration, broken: false };
  }
}

/**
 * El volumen de cada tramo, respecto a los más altos. No al más alto de todos:
 * un golpe suelto, como el clic al empezar, aplastaría la voz.
 */
function peaks(samples: Float32Array): number[] | null {
  const size = samples.length / BARS;
  if (size < 1) return null;
  const bars = Array.from({ length: BARS }, (_, i) => {
    const end = Math.floor((i + 1) * size);
    let sum = 0;
    let n = 0;
    for (let j = Math.floor(i * size); j < end; j++, n++) sum += samples[j] * samples[j];
    return Math.sqrt(sum / n);
  });
  const sorted = [...bars].sort((a, b) => a - b);
  const loud = sorted[Math.floor(BARS * 0.9) - 1];
  const full = Math.max(loud, QUIET);
  return bars.map((b) => Math.min(1, b / full) ** 0.7);
}
