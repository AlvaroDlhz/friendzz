// Elementos del tablero: qué son, cómo se dibujan y cómo se tocan. El nodo
// los guarda y reparte como JSON sin mirarlos; su forma solo se decide aquí.

export type Shape = 'pen' | 'rect' | 'ellipse' | 'line' | 'arrow' | 'text' | 'image';
/** Las imágenes no se dibujan con una herramienta: se pegan o se sueltan. */
export type Tool = 'select' | 'hand' | 'eraser' | Exclude<Shape, 'image'>;

export interface Item {
  id: string;
  t: Shape;
  /**
   * Rectángulo que ocupa. En líneas y flechas, `w` y `h` son el vector desde
   * el origen hasta la punta y pueden ser negativos.
   */
  x: number;
  y: number;
  w: number;
  h: number;
  /** Trazo a mano: puntos x,y seguidos, relativos a `x`,`y`. */
  pts?: number[];
  text?: string;
  /** Imagen: va entera dentro del elemento, ya reducida para caber. */
  src?: string;
  color: string;
  /** Grosor del trazo o, en un texto, tamaño de letra. */
  size: number;
  /** Orden de apilado: lo mayor queda encima. */
  z: number;
  /**
   * Giro en radianes alrededor de su centro. Solo lo llevan rectángulos,
   * elipses, textos e imágenes: en trazos y líneas el giro va ya en los puntos.
   */
  r?: number;
}

/** Un recuadro girado: su centro, su tamaño y su ángulo. */
export interface Frame {
  cx: number;
  cy: number;
  w: number;
  h: number;
  r: number;
}

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Colores que se distinguen bien sobre el fondo oscuro del tablero. */
export const COLORS = [
  '#f1f4f7',
  '#93a0ac',
  '#f07178',
  '#f2a65a',
  '#f5d76e',
  '#9fd0ab',
  '#7fb4f0',
  '#c39df0',
];
/** Grosor de trazo y tamaño de letra de cada tamaño (pequeño, medio, grande). */
export const STROKES = [2, 4, 8];
export const FONTS = [16, 24, 40];
export const LINE_HEIGHT = 1.25;

const SHAPES: Shape[] = ['pen', 'rect', 'ellipse', 'line', 'arrow', 'text', 'image'];
/** Solo fotos y capturas: nada que pueda llevar código dentro, como un SVG. */
const IMAGE_SRC = /^data:image\/(?:webp|jpeg|png);base64,[A-Za-z0-9+/]+=*$/;
/** Lo que puede ocupar una imagen escrita para que su elemento quepa en el chat. */
const MAX_IMAGE_SRC = 47_000;
/** El lado más largo con el que se guarda una imagen, como mucho. */
const MAX_IMAGE_SIDE = 1280;
const MAX_POINTS = 4000;
/** Los que guardan su giro aparte en vez de llevarlo en los puntos. */
const TURNS: Shape[] = ['rect', 'ellipse', 'text', 'image'];
const MAX_TEXT = 2000;

export function newId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

const round = (n: number) => Math.round(n * 100) / 100;

/** El JSON que se guarda y viaja; el identificador va aparte. */
export function serialize(item: Item): string {
  const out: Record<string, unknown> = {
    t: item.t,
    x: round(item.x),
    y: round(item.y),
    w: round(item.w),
    h: round(item.h),
    color: item.color,
    size: item.size,
    z: item.z,
  };
  if (item.pts) out.pts = item.pts.map((n) => Math.round(n * 10) / 10);
  if (item.text !== undefined) out.text = item.text;
  if (item.src !== undefined) out.src = item.src;
  if (item.r) out.r = Math.round(item.r * 10000) / 10000;
  return JSON.stringify(out);
}

/** Lee un elemento recibido, o `null` si no tiene una forma que se entienda. */
export function parse(id: string, data: string | object): Item | null {
  let raw: Record<string, unknown>;
  try {
    raw = typeof data === 'string' ? JSON.parse(data) : (data as Record<string, unknown>);
  } catch {
    return null;
  }
  if (!raw || typeof raw !== 'object') return null;
  const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
  const t = raw.t as Shape;
  const x = num(raw.x);
  const y = num(raw.y);
  const w = num(raw.w);
  const h = num(raw.h);
  const size = num(raw.size);
  const z = num(raw.z);
  if (!SHAPES.includes(t) || x === null || y === null || w === null || h === null) return null;
  if (size === null || size <= 0 || size > 400 || z === null) return null;
  if (typeof raw.color !== 'string' || !/^#[0-9a-f]{6}$/i.test(raw.color)) return null;
  const item: Item = { id, t, x, y, w, h, color: raw.color, size, z };
  if (t === 'pen') {
    const pts = raw.pts;
    if (!Array.isArray(pts) || pts.length < 2 || pts.length % 2 || pts.length > MAX_POINTS * 2) {
      return null;
    }
    if (!pts.every((n) => typeof n === 'number' && Number.isFinite(n))) return null;
    item.pts = pts as number[];
  }
  if (t === 'text') {
    if (typeof raw.text !== 'string' || !raw.text || raw.text.length > MAX_TEXT) return null;
    item.text = raw.text;
  }
  if (t === 'image') {
    const src = raw.src;
    if (typeof src !== 'string' || src.length > MAX_IMAGE_SRC || !IMAGE_SRC.test(src)) return null;
    if (w <= 0 || h <= 0) return null;
    item.src = src;
  }
  if (TURNS.includes(t)) {
    const r = num(raw.r);
    if (r) item.r = r;
  }
  return item;
}

/** El rectángulo que ocupa, con ancho y alto positivos. */
export function bounds(item: Item): Box {
  return {
    x: Math.min(item.x, item.x + item.w),
    y: Math.min(item.y, item.y + item.h),
    w: Math.abs(item.w),
    h: Math.abs(item.h),
  };
}

/** Gira un punto alrededor de otro. */
export function spin(px: number, py: number, cx: number, cy: number, angle: number) {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const dx = px - cx;
  const dy = py - cy;
  return { x: cx + dx * cos - dy * sin, y: cy + dx * sin + dy * cos };
}

/** El recuadro del elemento, con su giro. */
export function frameOf(item: Item): Frame {
  const box = bounds(item);
  return { cx: box.x + box.w / 2, cy: box.y + box.h / 2, w: box.w, h: box.h, r: item.r ?? 0 };
}

/** El rectángulo derecho que lo envuelve, también cuando está girado. */
export function outer(item: Item): Box {
  const box = bounds(item);
  if (!item.r) return box;
  const cos = Math.abs(Math.cos(item.r));
  const sin = Math.abs(Math.sin(item.r));
  const w = box.w * cos + box.h * sin;
  const h = box.w * sin + box.h * cos;
  return { x: box.x + box.w / 2 - w / 2, y: box.y + box.h / 2 - h / 2, w, h };
}

/** Coloca un trazo a partir de sus puntos en el tablero: x,y seguidos. */
export function penBox(points: number[]) {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (let i = 0; i < points.length; i += 2) {
    minX = Math.min(minX, points[i]);
    maxX = Math.max(maxX, points[i]);
    minY = Math.min(minY, points[i + 1]);
    maxY = Math.max(maxY, points[i + 1]);
  }
  return {
    x: minX,
    y: minY,
    w: maxX - minX,
    h: maxY - minY,
    pts: points.map((n, i) => n - (i % 2 ? minY : minX)),
  };
}

/** Los puntos de un trazo, en coordenadas del tablero. */
function penPoints(item: Item): number[] {
  return (item.pts ?? []).map((n, i) => n + (i % 2 ? item.y : item.x));
}

const TEXT_MIN = 6;
const TEXT_MAX = 400;

/**
 * El elemento estirado desde un punto fijo. `sx` y `sy` van a lo largo de los
 * ejes de un recuadro girado `angle`; si son distintos, el elemento tiene que
 * estar girado igual que el recuadro (o no girar, como los trazos).
 */
export function scaled(
  item: Item,
  ax: number,
  ay: number,
  sx: number,
  sy: number,
  angle: number,
): Item {
  const map = (px: number, py: number) => {
    const local = spin(px, py, ax, ay, -angle);
    return spin(ax + (local.x - ax) * sx, ay + (local.y - ay) * sy, ax, ay, angle);
  };
  if (item.t === 'pen') {
    const points = penPoints(item);
    for (let i = 0; i < points.length; i += 2) {
      const to = map(points[i], points[i + 1]);
      points[i] = to.x;
      points[i + 1] = to.y;
    }
    return { ...item, ...penBox(points) };
  }
  if (item.t === 'line' || item.t === 'arrow') {
    const from = map(item.x, item.y);
    const to = map(item.x + item.w, item.y + item.h);
    return { ...item, x: from.x, y: from.y, w: to.x - from.x, h: to.y - from.y };
  }
  const box = bounds(item);
  const center = map(box.x + box.w / 2, box.y + box.h / 2);
  let w = Math.max(Math.abs(box.w * sx), 1);
  let h = Math.max(Math.abs(box.h * sy), 1);
  const next = { ...item };
  if (item.t === 'text') {
    // En un texto lo que cambia es el tamaño de la letra, dentro de lo legible.
    next.size = Math.min(TEXT_MAX, Math.max(TEXT_MIN, item.size * Math.abs(sx)));
    w = (box.w * next.size) / item.size;
    h = (box.h * next.size) / item.size;
  }
  return { ...next, x: center.x - w / 2, y: center.y - h / 2, w, h };
}

/** El elemento girado `delta` radianes alrededor de un punto. */
export function turned(item: Item, cx: number, cy: number, delta: number): Item {
  if (item.t === 'pen') {
    const points = penPoints(item);
    for (let i = 0; i < points.length; i += 2) {
      const to = spin(points[i], points[i + 1], cx, cy, delta);
      points[i] = to.x;
      points[i + 1] = to.y;
    }
    return { ...item, ...penBox(points) };
  }
  if (item.t === 'line' || item.t === 'arrow') {
    const from = spin(item.x, item.y, cx, cy, delta);
    const to = spin(item.x + item.w, item.y + item.h, cx, cy, delta);
    return { ...item, x: from.x, y: from.y, w: to.x - from.x, h: to.y - from.y };
  }
  const box = bounds(item);
  const center = spin(box.x + box.w / 2, box.y + box.h / 2, cx, cy, delta);
  // El ángulo se guarda entre -π y π.
  const r = Math.atan2(Math.sin((item.r ?? 0) + delta), Math.cos((item.r ?? 0) + delta));
  const next: Item = { ...item, x: center.x - box.w / 2, y: center.y - box.h / 2, w: box.w, h: box.h };
  if (Math.abs(r) < 1e-4) delete next.r;
  else next.r = r;
  return next;
}

// ── Borrador ──────────────────────────────────────────────────────────

/** Las puntas de la flecha: a cada lado del final. */
function arrowHead(item: Item) {
  const ex = item.x + item.w;
  const ey = item.y + item.h;
  const length = Math.hypot(item.w, item.h);
  const head = Math.min(Math.max(12, item.size * 4), Math.max(length * 0.5, 1));
  const angle = Math.atan2(item.h, item.w);
  return [-1, 1].map((side) => ({
    x: ex - head * Math.cos(angle + side * 0.45),
    y: ey - head * Math.sin(angle + side * 0.45),
  }));
}

/**
 * El contorno de un elemento como líneas de puntos, que es lo que el borrador
 * sabe cortar. Un punto repetido deja una esquina viva al dibujarlo como trazo.
 * `null` en textos e imágenes, que no se cortan.
 */
function outlines(item: Item): { points: number[]; closed: boolean }[] | null {
  switch (item.t) {
    case 'pen':
      return [{ points: penPoints(item), closed: false }];
    case 'line':
      return [{ points: [item.x, item.y, item.x + item.w, item.y + item.h], closed: false }];
    case 'arrow': {
      const ex = item.x + item.w;
      const ey = item.y + item.h;
      const [left, right] = arrowHead(item);
      return [
        { points: [item.x, item.y, ex, ey], closed: false },
        { points: [left.x, left.y, ex, ey, ex, ey, right.x, right.y], closed: false },
      ];
    }
    case 'rect':
    case 'ellipse': {
      const box = bounds(item);
      const cx = box.x + box.w / 2;
      const cy = box.y + box.h / 2;
      const local: number[] = [];
      if (item.t === 'ellipse') {
        const rx = box.w / 2;
        const ry = box.h / 2;
        const steps = Math.round(Math.min(160, Math.max(24, (rx + ry) / 3)));
        for (let i = 0; i <= steps; i++) {
          const a = (i / steps) * Math.PI * 2;
          local.push(cx + rx * Math.cos(a), cy + ry * Math.sin(a));
        }
      } else {
        const radius = Math.min(8, box.w / 4, box.h / 4);
        // Cada esquina: su centro y el ángulo en que empieza el arco.
        const corners = [
          [box.x + box.w - radius, box.y + radius, -Math.PI / 2],
          [box.x + box.w - radius, box.y + box.h - radius, 0],
          [box.x + radius, box.y + box.h - radius, Math.PI / 2],
          [box.x + radius, box.y + radius, Math.PI],
        ];
        for (const [ox, oy, start] of corners) {
          for (let i = 0; i <= 4; i++) {
            const a = start + (i / 4) * (Math.PI / 2);
            const x = ox + radius * Math.cos(a);
            const y = oy + radius * Math.sin(a);
            local.push(x, y);
            // Los lados rectos empiezan y acaban en esquina viva.
            if (i === 0 || i === 4) local.push(x, y);
          }
        }
        local.push(local[0], local[1]);
      }
      if (item.r) {
        for (let i = 0; i < local.length; i += 2) {
          const to = spin(local[i], local[i + 1], cx, cy, item.r);
          local[i] = to.x;
          local[i + 1] = to.y;
        }
      }
      return [{ points: local, closed: true }];
    }
    default:
      return null;
  }
}

/**
 * Pasa el borrador de `(ax, ay)` a `(bx, by)` sobre un elemento y devuelve lo
 * que queda de él, como trazos: varios si lo parte, ninguno si lo borra entero.
 * `null` si no lo toca. El primer trozo conserva el identificador.
 */
export function erase(
  item: Item,
  ax: number,
  ay: number,
  bx: number,
  by: number,
  radius: number,
): Item[] | null {
  const shapes = outlines(item);
  if (!shapes) return null;
  const box = outer(item);
  const reach = radius + item.size / 2;
  if (
    Math.max(ax, bx) < box.x - reach ||
    Math.min(ax, bx) > box.x + box.w + reach ||
    Math.max(ay, by) < box.y - reach ||
    Math.min(ay, by) > box.y + box.h + reach
  ) {
    return null;
  }
  const gone = (px: number, py: number) => toSegment(px, py, ax, ay, bx, by) <= radius;
  // Solo se miran de cerca los tramos que pasan junto al borrador.
  const near = (x1: number, y1: number, x2: number, y2: number) =>
    Math.min(x1, x2) <= Math.max(ax, bx) + radius &&
    Math.max(x1, x2) >= Math.min(ax, bx) - radius &&
    Math.min(y1, y2) <= Math.max(ay, by) + radius &&
    Math.max(y1, y2) >= Math.min(ay, by) - radius;
  const step = Math.max(radius / 4, 0.5);

  let touched = false;
  const pieces: number[][] = [];
  for (const shape of shapes) {
    const points = shape.points;
    const runs: number[][] = [];
    let run: number[] = [];
    const visit = (x: number, y: number) => {
      if (gone(x, y)) {
        touched = true;
        if (run.length > 0) runs.push(run);
        run = [];
      } else {
        run.push(x, y);
      }
    };
    visit(points[0], points[1]);
    for (let i = 2; i < points.length; i += 2) {
      const x1 = points[i - 2];
      const y1 = points[i - 1];
      const x2 = points[i];
      const y2 = points[i + 1];
      const length = Math.hypot(x2 - x1, y2 - y1);
      if (length > step && near(x1, y1, x2, y2)) {
        // El tramo se recorre a pasos cortos para cortar justo por el borde.
        const parts = Math.min(Math.ceil(length / step), 2000);
        const inside: boolean[] = [];
        for (let k = 1; k < parts; k++) {
          inside.push(gone(x1 + ((x2 - x1) * k) / parts, y1 + ((y2 - y1) * k) / parts));
        }
        // Si el borrador no lo toca, se queda con sus dos puntos de siempre.
        if (inside.includes(true)) {
          inside.forEach((_, k) =>
            visit(x1 + ((x2 - x1) * (k + 1)) / parts, y1 + ((y2 - y1) * (k + 1)) / parts),
          );
        }
      }
      visit(x2, y2);
    }
    if (run.length > 0) runs.push(run);
    // En una figura cerrada, el final y el principio son el mismo trozo.
    if (shape.closed && runs.length > 1 && !gone(points[0], points[1])) {
      const first = runs.shift()!;
      runs[runs.length - 1].push(...first.slice(2));
    }
    pieces.push(...runs);
  }
  if (!touched) return null;

  const out: Item[] = [];
  const base = { t: 'pen' as const, color: item.color, size: item.size, z: item.z };
  for (const piece of pieces) {
    // Un punto suelto solo cuenta si el trazo ya era un punto.
    if (piece.length < 4 && points(item) > 1) continue;
    // Los trozos muy largos se reparten para no pasar del tope de puntos.
    for (let from = 0; from < piece.length; from += (MAX_POINTS - 2) * 2) {
      const part = piece.slice(from, from + MAX_POINTS * 2);
      if (part.length < 4 && from > 0) break;
      out.push({ id: out.length === 0 ? item.id : newId(), ...base, ...penBox(part) });
    }
  }
  return out;
}

const points = (item: Item) => (item.t === 'pen' ? (item.pts?.length ?? 0) / 2 : 2);

export function intersects(a: Box, b: Box): boolean {
  return a.x <= b.x + b.w && b.x <= a.x + a.w && a.y <= b.y + b.h && b.y <= a.y + a.h;
}

function toSegment(px: number, py: number, ax: number, ay: number, bx: number, by: number) {
  const dx = bx - ax;
  const dy = by - ay;
  const len = dx * dx + dy * dy;
  const t = len === 0 ? 0 : Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / len));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

/** Si el punto toca el elemento. Las figuras huecas solo se tocan por el borde. */
export function hit(item: Item, px: number, py: number, tolerance: number): boolean {
  const reach = tolerance + item.size / 2;
  const box = bounds(item);
  if (item.r) {
    // Se mira como si el elemento estuviera derecho y el punto, girado al revés.
    const at = spin(px, py, box.x + box.w / 2, box.y + box.h / 2, -item.r);
    px = at.x;
    py = at.y;
  }
  if (
    px < box.x - reach ||
    py < box.y - reach ||
    px > box.x + box.w + reach ||
    py > box.y + box.h + reach
  ) {
    return false;
  }
  switch (item.t) {
    case 'text':
    case 'image':
      return true;
    case 'line':
    case 'arrow':
      return toSegment(px, py, item.x, item.y, item.x + item.w, item.y + item.h) <= reach;
    case 'rect': {
      const inside =
        px > box.x + reach &&
        py > box.y + reach &&
        px < box.x + box.w - reach &&
        py < box.y + box.h - reach;
      return !inside;
    }
    case 'ellipse': {
      const rx = box.w / 2;
      const ry = box.h / 2;
      if (rx < 1 || ry < 1) return true;
      const d = Math.hypot((px - box.x - rx) / rx, (py - box.y - ry) / ry);
      return Math.abs(d - 1) * Math.min(rx, ry) <= reach;
    }
    case 'pen': {
      const pts = item.pts ?? [];
      const lx = px - item.x;
      const ly = py - item.y;
      if (pts.length === 2) return Math.hypot(lx - pts[0], ly - pts[1]) <= reach;
      for (let i = 0; i + 3 < pts.length; i += 2) {
        if (toSegment(lx, ly, pts[i], pts[i + 1], pts[i + 2], pts[i + 3]) <= reach) return true;
      }
      return false;
    }
  }
}

/** Mide un texto con la letra ya puesta en `ctx`. */
export function measureText(ctx: CanvasRenderingContext2D, text: string, size: number, font: string) {
  ctx.font = `${size}px ${font}`;
  const lines = text.split('\n');
  const w = Math.max(...lines.map((line) => ctx.measureText(line).width), size / 2);
  return { w: Math.ceil(w), h: Math.ceil(lines.length * size * LINE_HEIGHT) };
}

// ── Imágenes ──────────────────────────────────────────────────────────

const pictures = new Map<string, HTMLImageElement>();
let repaint = () => {};

/** A quién avisar cuando una imagen termina de cargarse y ya se puede pintar. */
export function onPictureReady(notify: () => void) {
  repaint = notify;
}

/** La imagen lista para pintar, o `null` mientras se carga. */
function picture(src: string): HTMLImageElement | null {
  let image = pictures.get(src);
  if (!image) {
    // Las que ya no están en ningún tablero abierto no se guardan para siempre.
    if (pictures.size >= 300) pictures.delete(pictures.keys().next().value!);
    image = new Image();
    image.onload = () => repaint();
    image.src = src;
    pictures.set(src, image);
  }
  return image.complete && image.naturalWidth > 0 ? image : null;
}

/**
 * Prepara una imagen para el tablero: la encoge y comprime hasta que cabe en
 * un elemento. Devuelve también su tamaño original, o `null` si no se pudo leer.
 */
export async function toPicture(
  file: Blob,
): Promise<{ src: string; w: number; h: number } | null> {
  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    return null;
  }
  const canvas = document.createElement('canvas');
  const c = canvas.getContext('2d');
  if (!c || bitmap.width === 0 || bitmap.height === 0) return null;
  // WebP guarda la transparencia; donde no se pueda escribir, JPEG sobre blanco.
  canvas.width = canvas.height = 1;
  const webp = canvas.toDataURL('image/webp').startsWith('data:image/webp');
  const type = webp ? 'image/webp' : 'image/jpeg';
  const longest = Math.max(bitmap.width, bitmap.height);
  try {
    for (let side = Math.min(MAX_IMAGE_SIDE, longest); side >= 32; side = Math.floor(side * 0.8)) {
      const scale = side / longest;
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      if (!webp) {
        c.fillStyle = '#ffffff';
        c.fillRect(0, 0, canvas.width, canvas.height);
      }
      c.imageSmoothingQuality = 'high';
      c.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      for (const quality of [0.8, 0.6]) {
        const src = canvas.toDataURL(type, quality);
        if (src.length <= MAX_IMAGE_SRC && IMAGE_SRC.test(src)) {
          return { src, w: bitmap.width, h: bitmap.height };
        }
      }
    }
    return null;
  } finally {
    bitmap.close();
  }
}

/** Dibuja un elemento en coordenadas del tablero. */
export function draw(ctx: CanvasRenderingContext2D, item: Item, font: string) {
  if (!item.r) return paint(ctx, item, font);
  const box = bounds(item);
  const cx = box.x + box.w / 2;
  const cy = box.y + box.h / 2;
  ctx.save();
  ctx.translate(cx, cy);
  ctx.rotate(item.r);
  ctx.translate(-cx, -cy);
  paint(ctx, item, font);
  ctx.restore();
}

function paint(ctx: CanvasRenderingContext2D, item: Item, font: string) {
  ctx.strokeStyle = item.color;
  ctx.fillStyle = item.color;
  ctx.lineWidth = item.size;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  switch (item.t) {
    case 'image': {
      const box = bounds(item);
      const image = picture(item.src ?? '');
      if (image) {
        ctx.drawImage(image, box.x, box.y, box.w, box.h);
      } else {
        // Mientras se carga, el hueco que ocupará.
        ctx.fillStyle = 'rgba(147, 160, 172, 0.16)';
        ctx.fillRect(box.x, box.y, box.w, box.h);
      }
      return;
    }
    case 'pen': {
      const pts = item.pts ?? [];
      ctx.beginPath();
      if (pts.length === 2) {
        ctx.arc(item.x + pts[0], item.y + pts[1], item.size / 2, 0, Math.PI * 2);
        ctx.fill();
        return;
      }
      ctx.moveTo(item.x + pts[0], item.y + pts[1]);
      // Curvas por los puntos medios: el trazo sale suave, sin esquinas.
      for (let i = 2; i + 3 < pts.length; i += 2) {
        const mx = (pts[i] + pts[i + 2]) / 2;
        const my = (pts[i + 1] + pts[i + 3]) / 2;
        ctx.quadraticCurveTo(item.x + pts[i], item.y + pts[i + 1], item.x + mx, item.y + my);
      }
      ctx.lineTo(item.x + pts[pts.length - 2], item.y + pts[pts.length - 1]);
      ctx.stroke();
      return;
    }
    case 'rect': {
      const box = bounds(item);
      ctx.beginPath();
      ctx.roundRect(box.x, box.y, box.w, box.h, Math.min(8, box.w / 4, box.h / 4));
      ctx.stroke();
      return;
    }
    case 'ellipse': {
      const box = bounds(item);
      ctx.beginPath();
      ctx.ellipse(box.x + box.w / 2, box.y + box.h / 2, box.w / 2, box.h / 2, 0, 0, Math.PI * 2);
      ctx.stroke();
      return;
    }
    case 'line':
    case 'arrow': {
      const ex = item.x + item.w;
      const ey = item.y + item.h;
      ctx.beginPath();
      ctx.moveTo(item.x, item.y);
      ctx.lineTo(ex, ey);
      if (item.t === 'arrow') {
        for (const tip of arrowHead(item)) {
          ctx.moveTo(ex, ey);
          ctx.lineTo(tip.x, tip.y);
        }
      }
      ctx.stroke();
      return;
    }
    case 'text': {
      ctx.font = `${item.size}px ${font}`;
      ctx.textBaseline = 'top';
      const lines = (item.text ?? '').split('\n');
      const leading = item.size * LINE_HEIGHT;
      lines.forEach((line, i) =>
        ctx.fillText(line, item.x, item.y + i * leading + (leading - item.size) / 2),
      );
      return;
    }
  }
}
