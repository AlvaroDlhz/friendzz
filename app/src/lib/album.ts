// Fotos enviadas seguidas: cuáles se enseñan juntas y en qué filas. Solo es
// cosa de la vista: cada una sigue siendo su propio mensaje.
import type { FileInfo, Message } from './api';
import { sameDay } from './format';

/** Lo más que puede pasar entre una foto y la siguiente. */
const GAP_MS = 60_000;
/** Con más, se abre otro grupo debajo: no se esconde ninguna. */
const MAX = 10;

/** Medidas de referencia, las de `--media-*` en `app.css`. */
const WIDTH = 280;
const HEIGHT = 374;

/** Más estrechas que esto se verían borrosas al ensancharlas. */
const SMALL = 230;

/** Cómo se enseña una foto o un vídeo, siempre entero y sin relleno. */
export interface Shape {
  /** Ancho entre alto. */
  ratio: number;
  /** La proporción es la de verdad: la imagen llena el hueco exacto. */
  exact: boolean;
  /** Una imagen pequeña no pasa de su propio ancho. */
  own: number | null;
  /** Queda tan estrecha que debajo no se leería un texto. */
  narrow: boolean;
}

export function shape(file: FileInfo): Shape {
  if (!(file.width > 0 && file.height > 0)) {
    return { ratio: 4 / 3, exact: false, own: null, narrow: false };
  }
  const real = file.width / file.height;
  // Unas medidas disparatadas no pueden estirar el chat sin fin.
  const ratio = Math.min(40, Math.max(1 / 12, real));
  const own = file.kind === 'image' && file.width < SMALL ? file.width : null;
  const width = Math.min(WIDTH, HEIGHT * ratio, own ?? WIDTH);
  return { ratio, exact: ratio === real, own, narrow: width < 160 };
}

/** Un mensaje suelto o varias fotos seguidas. */
export interface Entry {
  msgs: Message[];
  /** El mensaje que va justo antes. */
  prev: Message | undefined;
}

/**
 * Una foto, un GIF o un vídeo sin nada más: ni texto ni cita. Las muy pequeñas
 * y las tiras larguísimas van sueltas: en una fila habría que agrandarlas,
 * recortarlas o rellenar los lados.
 */
function plain(m: Message): boolean {
  if (!m.file || m.file.kind === 'file' || m.sticker || m.poll || m.text || m.replyTo) return false;
  const { own, ratio } = shape(m.file);
  return own === null && ratio >= 0.4;
}

function together(a: Message, b: Message): boolean {
  return (
    plain(a) &&
    plain(b) &&
    a.author === b.author &&
    Math.abs(b.ts - a.ts) <= GAP_MS &&
    sameDay(a.ts, b.ts)
  );
}

export function entries(list: Message[]): Entry[] {
  const out: Entry[] = [];
  list.forEach((msg, i) => {
    const prev = list[i - 1];
    const group = out.at(-1)?.msgs;
    if (prev && group && group.length < MAX && together(prev, msg) && rows([...group, msg])) group.push(msg);
    else out.push({ msgs: [msg], prev });
  });
  return out;
}

const IDEAL = 105;
/** Por debajo de este alto, una fila compartida no se distingue. */
const LOW = 64;
/** Ni de este ancho: no cabrían sus botones. */
const THIN = 48;
const PER_ROW = 4;

export interface Tile {
  msg: Message;
  /** Proporción de la foto, que es también la de su hueco. */
  ratio: number;
}

/**
 * Reparte las fotos, en su orden, en filas que llenan todo el ancho. En una
 * fila todas tienen el mismo alto, así que ninguna se recorta. Entre todos los
 * repartos se queda el de filas más parejas. Si no hay ninguno en el que todas
 * se vean bien, devuelve `null` y la última empieza otro grupo.
 */
export function rows(msgs: Message[]): Tile[][] | null {
  /** El mejor reparto de las primeras `n` fotos. */
  const best: { cost: number; rows: Tile[][] }[] = [{ cost: 0, rows: [] }];
  for (let n = 1; n <= msgs.length; n++) {
    let pick = { cost: Infinity, rows: [] as Tile[][] };
    for (let size = 1; size <= Math.min(PER_ROW, n); size++) {
      const before = best[n - size]!;
      const row = msgs.slice(n - size, n).map((msg) => ({ msg, ratio: shape(msg.file!).ratio }));
      const height = WIDTH / row.reduce((sum, tile) => sum + tile.ratio, 0);
      if (height > HEIGHT) continue;
      const thinnest = height * Math.min(...row.map((tile) => tile.ratio));
      if (size > 1 && (height < LOW || thinnest < THIN)) continue;
      const cost = before.cost + Math.log(height / IDEAL) ** 2;
      if (cost < pick.cost) pick = { cost, rows: [...before.rows, row] };
    }
    best.push(pick);
  }
  const last = best[msgs.length]!;
  return Number.isFinite(last.cost) ? last.rows : null;
}
