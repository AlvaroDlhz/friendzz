// Elementos del tablero: qué son, cómo se dibujan y cómo se tocan. El nodo
// los guarda y reparte como JSON sin mirarlos; su forma solo se decide aquí.

export type Shape = 'pen' | 'rect' | 'ellipse' | 'line' | 'arrow' | 'text' | 'image';
/** Las imágenes no se dibujan con una herramienta: se pegan o se sueltan. */
export type Tool = 'select' | 'hand' | Exclude<Shape, 'image'>;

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
        const length = Math.hypot(item.w, item.h);
        const head = Math.min(Math.max(12, item.size * 4), Math.max(length * 0.5, 1));
        const angle = Math.atan2(item.h, item.w);
        for (const side of [-1, 1]) {
          ctx.moveTo(ex, ey);
          ctx.lineTo(
            ex - head * Math.cos(angle + side * 0.45),
            ey - head * Math.sin(angle + side * 0.45),
          );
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
