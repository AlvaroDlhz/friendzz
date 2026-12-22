// Cuánto dura de verdad un audio, contando lo que lleva dentro.
//
// La duración que declara un archivo la escribe quien lo hizo: uno de pocos
// megas puede decir «un minuto» y guardar horas, que al descomprimirse llenan
// la memoria. Aquí se suma paquete a paquete, sin descomprimir nada.
//
// Solo se entiende lo que hace falta: WebM con una pista Opus, que es lo que
// graba friendzz, y MP3. Es estricto a propósito: ante cualquier cosa rara o
// desconocida devuelve `null`, y quien pregunta no debe descomprimirlo.

/** Segundos de audio que hay dentro, o `null` si no se sabe con seguridad. */
export function realSeconds(data: Uint8Array): number | null {
  if (data[0] === 0x1a && data[1] === 0x45) return webmSeconds(data);
  return mp3Seconds(data);
}

// ── WebM con Opus ─────────────────────────────────────────────────────

const EBML = 0x1a45dfa3;
const SEGMENT = 0x18538067;
const TRACKS = 0x1654ae6b;
const CLUSTER = 0x1f43b675;
/** Lo que puede haber junto a la pista y al sonido, y no importa. */
const SEGMENT_EXTRAS = [0x114d9b74, 0x1549a966, 0x1c53bb6b, 0x1043a770, 0x1254c367, 0x1941a469];
const FILLERS = [0xec, 0xbf];
const TRACK = 0xae;
const CODEC = 0x86;
const CODEC_SETUP = 0x63a2;
const ENCODINGS = 0x6d80;
const SIMPLE_BLOCK = 0xa3;
const BLOCK_GROUP = 0xa0;
const BLOCK = 0xa1;
const CLUSTER_EXTRAS = [0xe7, 0xa7, 0xab];
const GROUP_EXTRAS = [0x9b, 0xfb, 0x75a1, 0x75a2, 0xfa];

/** El archivo no es de los que se entienden. */
class Odd extends Error {}

interface Element {
  id: number;
  start: number;
  /** `null` si no lo dice: acaba donde empiece otro de su altura. */
  end: number | null;
}

function element(data: Uint8Array, at: number, limit: number): Element {
  const idLength = Math.clz32(data[at]) - 23;
  if (at >= limit || idLength > 4 || at + idLength >= limit) throw new Odd();
  let id = 0;
  for (let i = 0; i < idLength; i++) id = id * 256 + data[at + i];
  const sizeAt = at + idLength;
  const sizeLength = Math.clz32(data[sizeAt]) - 23;
  const start = sizeAt + sizeLength;
  if (sizeLength > 8 || start > limit) throw new Odd();
  let size = data[sizeAt] & (0xff >> sizeLength);
  let unknown = size === 0xff >> sizeLength;
  for (let i = 1; i < sizeLength; i++) {
    size = size * 256 + data[sizeAt + i];
    unknown &&= data[sizeAt + i] === 0xff;
  }
  if (unknown) return { id, start, end: null };
  if (start + size > limit) throw new Odd();
  return { id, start, end: start + size };
}

/** Los elementos de un tramo, todos con su tamaño. */
function* children(data: Uint8Array, from: number, to: number) {
  for (let at = from; at < to; ) {
    const el = element(data, at, to);
    if (el.end === null) throw new Odd();
    yield { ...el, end: el.end };
    at = el.end;
  }
}

function webmSeconds(data: Uint8Array): number | null {
  try {
    const head = element(data, 0, data.length);
    if (head.id !== EBML || head.end === null) return null;
    const segment = element(data, head.end, data.length);
    if (segment.id !== SEGMENT || (segment.end ?? data.length) !== data.length) return null;

    let ms = 0;
    let tracks = 0;
    /** Dentro de un grupo sin tamaño, hasta que aparezca algo de fuera. */
    let open = false;
    for (let at = segment.start; at < data.length; ) {
      const el = element(data, at, data.length);
      if (el.id === CLUSTER) {
        if (!tracks) throw new Odd();
        open = el.end === null;
        if (el.end !== null) for (const c of children(data, el.start, el.end)) ms += inCluster(data, c);
        at = el.end ?? el.start;
        continue;
      }
      if (el.end === null) throw new Odd();
      if (el.id === TRACKS) {
        if (tracks++) throw new Odd();
        checkTracks(data, el.start, el.end);
        open = false;
      } else if (SEGMENT_EXTRAS.includes(el.id)) open = false;
      else if (open) ms += inCluster(data, { ...el, end: el.end });
      else if (!FILLERS.includes(el.id)) throw new Odd();
      at = el.end;
    }
    return ms / 1000;
  } catch (e) {
    if (e instanceof Odd) return null;
    throw e;
  }
}

/** Una sola pista, Opus, de uno o dos canales y sin cifrar ni comprimir. */
function checkTracks(data: Uint8Array, from: number, to: number) {
  const all = [...children(data, from, to)].filter((c) => !FILLERS.includes(c.id));
  if (all.length !== 1 || all[0].id !== TRACK) throw new Odd();
  let opus = false;
  let channels = 0;
  for (const { id, start, end } of children(data, all[0].start, all[0].end)) {
    if (id === ENCODINGS) throw new Odd();
    if (id === CODEC) opus = String.fromCharCode(...data.subarray(start, Math.min(end, start + 16))) === 'A_OPUS';
    // La cabecera «OpusHead»: los canales van detrás del nombre y la versión.
    if (id === CODEC_SETUP) channels = end - start > 9 ? data[start + 9] : 0;
  }
  if (!opus || channels < 1 || channels > 2) throw new Odd();
}

function inCluster(data: Uint8Array, { id, start, end }: Element & { end: number }): number {
  if (id === SIMPLE_BLOCK) return blockMs(data, start, end);
  if (id === BLOCK_GROUP) {
    let ms = 0;
    for (const c of children(data, start, end)) {
      if (c.id === BLOCK) ms += blockMs(data, c.start, c.end);
      else if (!GROUP_EXTRAS.includes(c.id) && !FILLERS.includes(c.id)) throw new Odd();
    }
    return ms;
  }
  if (!CLUSTER_EXTRAS.includes(id) && !FILLERS.includes(id)) throw new Odd();
  return 0;
}

function blockMs(data: Uint8Array, start: number, end: number): number {
  // Número de pista, momento (dos bytes) y opciones; después, el paquete.
  const flags = start + (Math.clz32(data[start]) - 23) + 2;
  // Varios paquetes en un bloque: nadie graba así.
  if (flags + 1 >= end || data[flags] & 0x06) throw new Odd();
  return opusMs(data, flags + 1, end);
}

/** Lo que dura un paquete Opus: lo dice su primer byte (RFC 6716, 3.1). */
function opusMs(data: Uint8Array, start: number, end: number): number {
  const config = data[start] >> 3;
  const frame =
    config < 12
      ? [10, 20, 40, 60][config & 3]
      : config < 16
        ? [10, 20][config & 1]
        : [2.5, 5, 10, 20][config & 3];
  const code = data[start] & 3;
  if (code === 3 && start + 1 >= end) throw new Odd();
  const ms = frame * (code === 0 ? 1 : code === 3 ? data[start + 1] & 63 : 2);
  if (ms === 0 || ms > 120) throw new Odd();
  return ms;
}

// ── MP3 ───────────────────────────────────────────────────────────────

const RATES = [44100, 48000, 32000];
const KBPS_1 = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const KBPS_2 = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

const starts = (data: Uint8Array, at: number, text: string) =>
  [...text].every((c, i) => data[at + i] === c.charCodeAt(0));

function mp3Seconds(data: Uint8Array): number | null {
  let at = 0;
  if (starts(data, 0, 'ID3')) {
    // Título, carátula… El tamaño va en grupos de siete bits.
    if (data.length < 10 || (data[6] | data[7] | data[8] | data[9]) & 0x80) return null;
    at = 10 + ((data[6] << 21) | (data[7] << 14) | (data[8] << 7) | data[9]);
  }
  const end = starts(data, data.length - 128, 'TAG') ? data.length - 128 : data.length;
  let seconds = 0;
  while (at < end) {
    if (at + 4 > end || data[at] !== 0xff || (data[at + 1] & 0xe6) !== 0xe2) return null;
    const version = (data[at + 1] >> 3) & 3;
    const kbps = (version === 3 ? KBPS_1 : KBPS_2)[data[at + 2] >> 4];
    const base = RATES[(data[at + 2] >> 2) & 3];
    if (version === 1 || !kbps || !base) return null;
    const rate = version === 3 ? base : version === 2 ? base / 2 : base / 4;
    const samples = version === 3 ? 1152 : 576;
    seconds += samples / rate;
    at += Math.floor((samples * kbps * 125) / rate) + ((data[at + 2] >> 1) & 1);
  }
  return seconds > 0 ? seconds : null;
}
