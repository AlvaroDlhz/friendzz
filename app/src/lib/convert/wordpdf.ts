// De Word a PDF. Coloca el documento línea a línea en páginas con texto de
// verdad, que se puede seleccionar y buscar. Lo que no sabe colocar en su sitio
// lo pone a continuación o lo apunta en `notes`: nada se pierde en silencio.
import { i18n, t } from '../i18n.svelte';
import { loadFont, writeFont, type Family, type Font } from './fonts';
import { ConvertError, LIMITS, stopIf, type Source } from './formats';
import { picture, writePicture } from './images';
import { deflate, hex4, PdfFile, pdfText } from './pdffile';
import {
  attr,
  borders,
  deep,
  kid,
  kids,
  on,
  points,
  shade,
  val,
  Word,
  type Border,
  type ParaLook,
  type Part,
  type RunLook,
  type Tab,
} from './word';

export interface WordPdf {
  blob: Blob;
  pages: number;
  /** Lo que puede verse distinto, o falta, con palabras para la persona. */
  notes: string[];
}

// ── Texto ───────────────────────────────────────────────────────────────

/** Una letra concreta, ya medida. */
interface Face {
  font: Font;
  family: Family;
  bold: boolean;
  italic: boolean;
  size: number;
  /** Cuánto se estrecha para ocupar lo mismo que la letra del documento. */
  squeeze: number;
  ascent: number;
  line: number;
  color: string;
  back?: string;
  underline: boolean;
  strike: boolean;
  rise: number;
  spacing: number;
  link?: string;
}

/** Signos que las letras no tienen (emojis, chino, árabe…), dibujados. */
interface Stamp {
  name: string;
  /** En partes del tamaño de la letra, desde el principio de la línea base. */
  x: number;
  y: number;
  w: number;
  h: number;
  advance: number;
  width: number;
  height: number;
  alpha: Uint8Array<ArrayBuffer>;
  rgb: Uint8Array<ArrayBuffer> | null;
  color: string;
}

interface Photo {
  name: string;
  file: string;
}

interface Piece {
  kind: 'text' | 'space' | 'stamp' | 'photo' | 'tab' | 'break' | 'page';
  face: Face;
  w: number;
  glyphs?: number[];
  text?: string;
  stamp?: Stamp;
  photo?: { photo: Photo; h: number; crop: number[]; turn: number };
  /** Detrás se puede cambiar de línea. */
  split?: boolean;
  rtl?: boolean;
  dots?: boolean;
  /** Una imagen flotante: el texto sigue en la línea de abajo. */
  alone?: boolean;
}

interface Line {
  pieces: Piece[];
  x: number;
  w: number;
  room: number;
  h: number;
  ascent: number;
  last: boolean;
  newPage?: boolean;
}

// ── Páginas ─────────────────────────────────────────────────────────────

interface Page {
  ops: string[];
  width: number;
  height: number;
  links: string[];
  section: Section;
  number: number;
  first: boolean;
}

interface Section {
  width: number;
  height: number;
  top: number;
  bottom: number;
  left: number;
  right: number;
  header: number;
  footer: number;
  flows: boolean;
  first: boolean;
  start?: number;
  roman: string;
  parts: Map<string, Part>;
}

/** Un trozo que va entero en una página: una línea, una fila de tabla… */
interface Atom {
  h: number;
  /** Espacio encima, que no se pone al empezar una página. */
  gap: number;
  /** No se separa del siguiente. */
  keep?: boolean;
  newPage?: boolean;
  section?: Section;
  draw?(page: Page, x: number, y: number): void;
  /** Una fila que no cabe se parte: lo que entra en `room` y lo que queda. */
  cut?(room: number): [Atom, Atom] | null;
  /** Encabezado de tabla que se repite al cambiar de página. */
  repeat?: Atom[];
}

type Issue =
  | 'drawn' | 'missing'
  | 'columns' | 'boxes' | 'floating' | 'notes' | 'contents' | 'changes'
  | 'shapes' | 'charts' | 'objects' | 'formulas' | 'linked' | 'images' | 'symbols' | 'comments';

/** Lo que se pone, pero no exactamente donde estaba. */
const MOVED: Issue[] = ['drawn', 'columns', 'boxes', 'floating', 'notes', 'formulas', 'contents', 'changes'];

const issueName = (issue: Issue): string =>
  ({
    drawn: () => t('emojis y alfabetos que nuestras letras no tienen (van como dibujo)'),
    missing: () => t('signos que tu computadora no sabe dibujar'),
    columns: () => t('columnas'),
    boxes: () => t('cuadros de texto'),
    floating: () => t('imágenes flotantes'),
    notes: () => t('notas al pie (van al final)'),
    contents: () => t('números de página del índice'),
    changes: () => t('cambios sin aceptar (salen aceptados)'),
    shapes: () => t('dibujos y formas'),
    charts: () => t('gráficos'),
    objects: () => t('objetos incrustados'),
    formulas: () => t('fórmulas (solo su texto)'),
    linked: () => t('imágenes enlazadas de internet'),
    images: () => t('imágenes que el navegador no sabe leer'),
    symbols: () => t('algunos símbolos'),
    comments: () => t('comentarios'),
  })[issue]();

const RTL = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]/;
/** Se escriben sin espacios: se puede cambiar de línea tras cada signo. */
const DENSE = /[\u2e80-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\uff00-\uffef]/;
const NO_START = /^[、。，．：；？！）」』】〉》〕”’ー々]/;
const EMOJI = /\p{Emoji_Presentation}|\ufe0f/u;

/** Los signos más usados de Symbol y Wingdings, que no siguen Unicode. */
const SYMBOLS: Record<string, string> = {
  a7: '▪', b7: '•', d8: '►', fc: '✓', fb: '✗', a8: '□', '6f': '□', fe: '☑', '52': '☑', '54': '☒', e0: '→',
  '6c': '●', '6e': '■', '71': '❑', '76': '❖', e8: '→', ae: '→', de: '⇒', b3: '≥', a3: '≤', b1: '±', b4: '×',
};

function symbol(code: number): string | undefined {
  return SYMBOLS[(code & 0xff).toString(16).padStart(2, '0')];
}

function roman(n: number): string {
  if (n < 1 || n > 3999) return String(n);
  let out = '';
  for (const [v, s] of [
    [1000, 'm'], [900, 'cm'], [500, 'd'], [400, 'cd'], [100, 'c'], [90, 'xc'], [50, 'l'], [40, 'xl'],
    [10, 'x'], [9, 'ix'], [5, 'v'], [4, 'iv'], [1, 'i'],
  ] as const) {
    for (; n >= v; n -= v) out += s;
  }
  return out;
}

function numeral(n: number, format: string): string {
  if (format === 'decimalZero') return String(n).padStart(2, '0');
  if (/Letter$/.test(format) && n > 0) {
    const letter = String.fromCharCode(97 + ((n - 1) % 26)).repeat(Math.min(5, Math.ceil(n / 26)));
    return format === 'upperLetter' ? letter.toUpperCase() : letter;
  }
  if (format === 'lowerRoman') return roman(n);
  if (format === 'upperRoman') return roman(n).toUpperCase();
  return String(n);
}

const n2 = (value: number) => String(Math.round(value * 100) / 100);
const rgb = (hex: string) =>
  [0, 2, 4].map((i) => Math.round((parseInt(hex.slice(i, i + 2), 16) / 255) * 1000) / 1000).join(' ');

/** Solo enlaces corrientes: nada de `javascript:` ni `file:`. */
function safeLink(target: string): string | undefined {
  try {
    const url = new URL(target);
    return ['http:', 'https:', 'mailto:'].includes(url.protocol) && url.href.length < 2000 ? url.href : undefined;
  } catch {
    return undefined;
  }
}

/** Qué letra nuestra se parece más, y cuánto hay que estrecharla. */
function match(font: string): { family: Family; squeeze: number; ascent?: number; line?: number } {
  if (/courier|consol|mono|menlo|monaco|typewriter/i.test(font)) return { family: 'Mono', squeeze: 1 };
  // Calibri es la de Word de muchos años, y más estrecha que Arial.
  if (/calibri|carlito/i.test(font)) return { family: 'Sans', squeeze: 0.9, ascent: 0.952, line: 1.22 };
  if (/narrow|condensed/i.test(font)) return { family: 'Sans', squeeze: 0.82 };
  if (/cambria|caladea/i.test(font)) return { family: 'Serif', squeeze: 1.05, ascent: 0.95, line: 1.172 };
  if (!/sans/i.test(font) && /times|serif|roman|georgia|garamond|palatino|bookman|century|baskerville|minion|song|ming/i.test(font)) {
    return { family: 'Serif', squeeze: 1 };
  }
  return { family: 'Sans', squeeze: 1 };
}

// ── Conversión ──────────────────────────────────────────────────────────

/** Dónde se está: cambia lo que vale «PAGE» y de dónde salen las imágenes. */
interface Place {
  part: Part;
  /** Lo más ancho y lo más alto que cabe. */
  height: number;
  page?: string;
  pages?: string;
  /** Aspecto que pone la tabla, por debajo del estilo del párrafo. */
  run?: RunLook;
  para?: ParaLook;
  depth: number;
}

class Layout {
  readonly issues = new Set<Issue>();
  readonly #word: Word;
  readonly #signal: AbortSignal;
  readonly #downloading: (busy: boolean) => void;
  readonly #fonts = new Map<string, Font>();
  readonly #stamps = new Map<string, Stamp>();
  readonly #photos = new Map<string, Photo | null>();
  readonly #data = new Map<string, Awaited<ReturnType<typeof picture>>>();
  /** El texto de los signos dibujados, para poder copiarlo y buscarlo. */
  readonly #hidden = new Map<string, number>();
  readonly #counts = new Map<string, number[]>();
  readonly #notes: Part[] = [];
  readonly #ctx: CanvasRenderingContext2D;
  #paused = performance.now();
  pages: Page[] = [];

  constructor(word: Word, signal: AbortSignal, downloading: (busy: boolean) => void) {
    this.#word = word;
    this.#signal = signal;
    this.#downloading = downloading;
    const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    if (!ctx) throw new ConvertError(t('Al navegador no le queda memoria para esto.'));
    this.#ctx = ctx;
  }

  /** Deja respirar a la ventana. Con un mensaje y no con un temporizador, que
      en una pestaña de fondo esperan un segundo cada uno. */
  async #breathe() {
    stopIf(this.#signal);
    if (performance.now() - this.#paused < 12) return;
    await new Promise<void>((resolve) => {
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = () => {
        port1.close();
        resolve();
      };
      port2.postMessage(0);
    });
    this.#paused = performance.now();
    stopIf(this.#signal);
  }

  async #face(look: RunLook, link?: string): Promise<Face> {
    const wanted = match(look.font ?? 'Times New Roman');
    const bold = look.bold ?? false;
    const italic = look.italic ?? false;
    const key = `${wanted.family}${bold}${italic}`;
    let font = this.#fonts.get(key);
    if (!font) {
      this.#downloading(true);
      font = await loadFont(wanted.family, bold, italic, this.#signal);
      this.#downloading(false);
      this.#fonts.set(key, font);
    }
    const full = look.size ?? 10;
    const raised = look.raise === 'superscript' || look.raise === 'subscript';
    return {
      font,
      family: wanted.family,
      bold,
      italic,
      size: raised ? full * 0.62 : full,
      squeeze: wanted.squeeze,
      ascent: (wanted.ascent ?? font.ascent) * full,
      line: (wanted.line ?? font.line) * full,
      color: look.color ?? '000000',
      back: look.back,
      underline: look.underline ?? false,
      strike: look.strike ?? false,
      rise: look.raise === 'superscript' ? full * 0.34 : look.raise === 'subscript' ? -full * 0.12 : 0,
      spacing: look.spacing ?? 0,
      link,
    };
  }

  /** Parte un texto en palabras medidas. */
  #shape(text: string, face: Face, out: Piece[]) {
    const { font, size, squeeze, spacing } = face;
    const clean = text.normalize('NFC').replace(/[\u0000-\u001f\u00ad\u200b\u2060\ufeff]/g, '');
    let glyphs: number[] = [];
    let word = '';
    let w = 0;
    const flush = (split = false) => {
      if (glyphs.length) out.push({ kind: 'text', face, w, glyphs, text: word, split });
      else if (split && out.length) out[out.length - 1].split = true;
      glyphs = [];
      word = '';
      w = 0;
    };
    const known = (code: number) => {
      // Un guion o un espacio que no dejan cambiar de línea se ven igual.
      const glyph = font.glyph(code) ?? (code === 0x2011 ? font.glyph(0x2d) : undefined);
      return code === 0xa0 || code === 0x202f ? font.glyph(0x20) : glyph;
    };
    const plain = (char: string) => {
      const code = char.codePointAt(0)!;
      const glyph = known(code)!;
      const step = font.width(glyph) * size * squeeze + spacing;
      if (!font.used.has(glyph)) font.used.set(glyph, char);
      if (char === ' ') {
        flush();
        out.push({ kind: 'space', face, w: step, glyphs: [glyph], text: ' ', split: true });
        return;
      }
      glyphs.push(glyph);
      word += char;
      w += step;
      if (char === '-' || char === '–' || char === '—') flush(true);
    };
    // Lo corriente va signo a signo; lo demás, por lo que se ve como uno solo.
    const simple = /^[\u0020-\u02ff\u0370-\u0482\u048a-\u052f\u2010-\u2027\u20ac]*$/.test(clean);
    const marks = simple ? clean : [...SEGMENTS.segment(clean)].map((s) => s.segment);
    let strange = '';
    const draw = () => {
      if (!strange) return;
      const stamp = this.#stamp(strange, face);
      out.push({
        kind: 'stamp',
        face,
        w: stamp.advance * size * (DENSE.test(strange) || EMOJI.test(strange) ? 1 : squeeze) + spacing,
        stamp,
        text: strange,
        rtl: RTL.test(strange),
      });
      strange = '';
    };
    for (const mark of marks) {
      const codes = [...mark];
      const fine = !RTL.test(mark) && !EMOJI.test(mark) && (codes.length === 1 ? known(mark.codePointAt(0)!) !== undefined : false);
      if (fine) {
        draw();
        plain(mark);
        continue;
      }
      if (/^\p{Co}/u.test(mark)) {
        const real = symbol(mark.codePointAt(0)!);
        if (!real) this.issues.add('symbols');
        flush();
        draw();
        this.#shape(real ?? '□', face, out);
        continue;
      }
      flush();
      if (DENSE.test(mark) || EMOJI.test(mark)) {
        draw();
        // El punto o la coma no pueden quedar al principio de la línea.
        const before = out.at(-1);
        if (NO_START.test(mark) && before?.kind === 'stamp') before.split = false;
        strange = mark;
        draw();
        out[out.length - 1].split = true;
      } else {
        strange += mark;
        if (strange.length > 60) draw();
      }
    }
    draw();
    flush();
  }

  /** Dibuja signos con las letras de la computadora, una vez por aspecto. */
  #stamp(text: string, face: Face): Stamp {
    const emoji = EMOJI.test(text);
    // A unos 300 puntos por pulgada, en tres tamaños para no repetir dibujos.
    const px = face.size <= 12 ? 48 : face.size <= 26 ? 96 : 192;
    const key = [text, px, face.family, face.bold, face.italic, face.color].join('|');
    const known = this.#stamps.get(key);
    if (known) return known;
    const ctx = this.#ctx;
    const generic = { Sans: 'sans-serif', Serif: 'serif', Mono: 'monospace' }[face.family];
    const style = `${face.italic ? 'italic ' : ''}${face.bold ? 'bold ' : ''}${px}px ${generic}`;
    const direction = RTL.test(text) ? 'rtl' : 'ltr';
    const ready = () => {
      ctx.font = style;
      ctx.textAlign = 'left';
      ctx.direction = direction;
      ctx.fillStyle = `#${face.color}`;
    };
    ready();
    const size = ctx.measureText(text);
    const pad = 2;
    const left = Math.ceil(size.actualBoundingBoxLeft) + pad;
    const up = Math.ceil(size.actualBoundingBoxAscent) + pad;
    const width = Math.min(8000, Math.max(1, left + Math.ceil(size.actualBoundingBoxRight) + pad));
    const height = Math.min(2000, Math.max(1, up + Math.ceil(size.actualBoundingBoxDescent) + pad));
    ctx.canvas.width = width;
    ctx.canvas.height = height;
    ready();
    ctx.fillText(text, left, up);
    const pixels = ctx.getImageData(0, 0, width, height).data;
    const alpha = new Uint8Array(width * height);
    const colors = emoji ? new Uint8Array(width * height * 3) : null;
    for (let i = 0; i < alpha.length; i++) {
      alpha[i] = pixels[i * 4 + 3];
      if (colors) colors.set(pixels.subarray(i * 4, i * 4 + 3), i * 3);
    }
    this.issues.add(this.#blank(text, style, size.width) ? 'missing' : 'drawn');
    const stamp: Stamp = {
      name: `S${this.#stamps.size}`,
      x: -left / px,
      y: (up - height) / px,
      w: width / px,
      h: height / px,
      advance: size.width / px,
      width,
      height,
      alpha,
      rgb: colors,
      color: face.color,
    };
    this.#stamps.set(key, stamp);
    return stamp;
  }

  /**
   * Si la computadora no tiene letra para `text`, el navegador pinta una caja
   * por signo: se reconoce porque es igual que la de uno que no existe.
   */
  #blank(text: string, style: string, width: number): boolean {
    const look = (what: string) => {
      const ctx = this.#ctx;
      ctx.canvas.width = ctx.canvas.height = 64;
      ctx.font = style.replace(/\d+px/, '48px');
      ctx.fillText(what, 2, 50);
      return ctx.getImageData(0, 0, 64, 64).data.join();
    };
    const [first] = text;
    if (width === 0 || !first.trim()) return false;
    const none = '\u{effff}';
    return look(first) === look(none);
  }

  // ── Párrafos ──────────────────────────────────────────────────────────

  async #photo(part: Part, id: string | undefined): Promise<Photo | null> {
    const relation = part.relations.get(id ?? '');
    if (!relation) {
      this.issues.add('images');
      return null;
    }
    if (relation.outside) {
      // Pedirla avisaría a quien la puso de que se abrió el documento.
      this.issues.add('linked');
      return null;
    }
    const known = this.#photos.get(relation.target);
    if (known !== undefined) return known;
    let photo: Photo | null = null;
    const bytes = await this.#word.file(relation.target);
    const source = bytes && sniff(bytes);
    if (source) {
      try {
        this.#data.set(relation.target, await picture(new Blob([bytes]), source));
        photo = { name: `I${this.#photos.size}`, file: relation.target };
      } catch (e) {
        if (!(e instanceof ConvertError)) throw e;
      }
    }
    if (!photo) this.issues.add('images');
    this.#photos.set(relation.target, photo);
    return photo;
  }

  async #drawing(el: Element, place: Place, face: Face, width: number, out: Piece[], boxes: Element[]) {
    const box = deep(el, 'txbxContent');
    if (box) {
      this.issues.add('boxes');
      for (const content of el.getElementsByTagNameNS('*', 'txbxContent')) {
        // Un cuadro dentro de otro ya sale con el de fuera.
        if (!content.parentElement?.closest('*|txbxContent')) boxes.push(content);
      }
    }
    const photos = [...el.getElementsByTagNameNS('*', 'pic')].filter((p) => deep(p, 'blip'));
    if (photos.length === 0 && !box) {
      const kind = deep(el, 'graphicData')?.getAttribute('uri') ?? '';
      this.issues.add(/chart|diagram/.test(kind) ? 'charts' : 'shapes');
      return;
    }
    const anchor = deep(el, 'anchor');
    if (anchor && photos.length) this.issues.add('floating');
    const extent = deep(el, 'extent');
    for (const photo of photos) {
      const blip = deep(photo, 'blip');
      const found = await this.#photo(place.part, attr(blip, 'embed') ?? attr(blip, 'link'));
      if (!found) continue;
      const own = deep(deep(photo, 'xfrm'), 'ext');
      const from = photos.length > 1 ? (own ?? extent) : (extent ?? own);
      const data = this.#data.get(found.file)!;
      const w = (parseFloat(from?.getAttribute('cx') ?? '') || data.width * 9525) / 12_700;
      const h = (parseFloat(from?.getAttribute('cy') ?? '') || data.height * 9525) / 12_700;
      const cut = deep(photo, 'srcRect');
      const crop = ['l', 't', 'r', 'b'].map((side) =>
        Math.max(0, Math.min(0.9, (parseFloat(cut?.getAttribute(side) ?? '0') || 0) / 100_000)),
      );
      if (crop[0] + crop[2] > 0.95 || crop[1] + crop[3] > 0.95) crop.fill(0);
      const turn = (parseFloat(deep(photo, 'xfrm')?.getAttribute('rot') ?? '0') || 0) / 60_000;
      this.#place(found, w, h, crop, turn, face, width, place, out);
      if (anchor) out.at(-1)!.alone = true;
    }
  }

  #place(photo: Photo, w: number, h: number, crop: number[], turn: number, face: Face, width: number, place: Place, out: Piece[]) {
    const scale = Math.min(1, width / w, place.height / h);
    out.push({
      kind: 'photo',
      face,
      w: Math.max(1, w * scale),
      photo: { photo, h: Math.max(1, h * scale), crop, turn },
      split: true,
    });
  }

  /** Todo lo que lleva un párrafo, en orden. */
  async #content(p: Element, base: RunLook, place: Place, width: number, boxes: Element[]): Promise<Piece[]> {
    const out: Piece[] = [];
    // Los campos («página 3») traen su orden, y detrás el último resultado.
    const fields: { code: string; showing: boolean; swap: boolean }[] = [];
    const swap = (code: string) =>
      /^\s*PAGE\b/i.test(code) ? place.page : /^\s*(NUMPAGES|SECTIONPAGES)\b/i.test(code) ? place.pages : undefined;

    const run = async (r: Element, link?: string) => {
      const own = kid(r, 'rPr');
      const look = { ...base, ...this.#word.style(val(own, 'rStyle')).run, ...this.#word.run(own) };
      if (look.hidden) return;
      const face = await this.#face(look, link);
      const say = (text: string) => {
        if (!look.small || look.caps) return this.#shape(look.caps ? text.toLocaleUpperCase() : text, face, out);
        for (const some of text.match(/\p{Ll}+|\P{Ll}+/gu) ?? []) {
          const low = /^\p{Ll}/u.test(some);
          this.#shape(some.toLocaleUpperCase(), low ? { ...face, size: face.size * 0.8 } : face, out);
        }
      };
      for (const el of r.children) {
        const field = fields.at(-1);
        const name = el.localName;
        if (name === 'fldChar') {
          const type = attr(el, 'fldCharType');
          if (type === 'begin') fields.push({ code: '', showing: false, swap: false });
          else if (type === 'separate' && field) {
            field.showing = true;
            if (/^\s*TOC\b/i.test(field.code)) this.issues.add('contents');
            const now = swap(field.code);
            if (now !== undefined) {
              field.swap = true;
              say(now);
            }
          } else if (type === 'end' && field) {
            // Sin resultado guardado, se pone ahora.
            const now = field.showing ? undefined : swap(field.code);
            fields.pop();
            if (now !== undefined) say(now);
          }
          continue;
        }
        if (name === 'instrText') {
          if (field && !field.showing) field.code += el.textContent ?? '';
          continue;
        }
        if (fields.some((f) => !f.showing || f.swap)) continue;
        if (name === 't') {
          const text = el.textContent ?? '';
          say(el.getAttribute('xml:space') === 'preserve' ? text : text.trim());
        } else if (name === 'tab') out.push({ kind: 'tab', face, w: 0, split: true });
        else if (name === 'br' || name === 'cr') {
          out.push({ kind: attr(el, 'type') === 'page' ? 'page' : 'break', face, w: 0 });
        } else if (name === 'noBreakHyphen') say('\u2011');
        else if (name === 'sym') {
          const real = symbol(parseInt(attr(el, 'char') ?? '', 16));
          if (!real) this.issues.add('symbols');
          say(real ?? '□');
        } else if (name === 'drawing') await this.#drawing(el, place, face, width, out, boxes);
        else if (name === 'AlternateContent') {
          const choice = kid(el, 'Choice') ?? kid(el, 'Fallback');
          for (const inner of choice?.children ?? []) {
            if (inner.localName === 'drawing') await this.#drawing(inner, place, face, width, out, boxes);
            else if (inner.localName === 'pict') await this.#old(inner, place, face, width, out, boxes);
          }
        } else if (name === 'pict' || name === 'object') await this.#old(el, place, face, width, out, boxes);
        else if (name === 'footnoteReference' || name === 'endnoteReference') {
          const note = this.#word.note(name === 'footnoteReference' ? 'footnotes' : 'endnotes', attr(el, 'id') ?? '');
          if (!note) continue;
          this.issues.add('notes');
          this.#notes.push(note);
          this.#shape(String(this.#notes.length), await this.#face({ ...look, raise: 'superscript' }, link), out);
        } else if (name === 'commentReference') this.issues.add('comments');
      }
    };

    const walk = async (parent: Element, link?: string, depth = 0): Promise<void> => {
      if (depth > 40) return;
      for (const el of parent.children) {
        const name = el.localName;
        if (name === 'r') await run(el, link);
        else if (name === 'hyperlink') {
          const relation = place.part.relations.get(attr(el, 'id') ?? '');
          await walk(el, relation?.outside ? safeLink(relation.target) : undefined, depth + 1);
        } else if (name === 'fldSimple') {
          const now = swap(attr(el, 'instr') ?? '');
          if (now === undefined) await walk(el, link, depth + 1);
          else this.#shape(now, await this.#face(base), out);
        } else if (name === 'oMath' || name === 'oMathPara') {
          this.issues.add('formulas');
          const text = [...el.getElementsByTagNameNS('*', 't')].map((e) => e.textContent).join('');
          this.#shape(text, await this.#face({ ...base, italic: true }), out);
        } else if (name === 'del' || name === 'moveFrom') this.issues.add('changes');
        else if (name === 'ins' || name === 'moveTo') {
          this.issues.add('changes');
          await walk(el, link, depth + 1);
        } else if (!name.endsWith('Pr')) await walk(el, link, depth + 1);
      }
    };
    await walk(p);
    return out.flatMap((piece, i) =>
      piece.alone && out.slice(i + 1).some((next) => next.kind !== 'space')
        ? [piece, { kind: 'break', face: piece.face, w: 0 } as Piece]
        : [piece],
    );
  }

  /** Dibujos como los guardaba Word antes de 2010. */
  async #old(el: Element, place: Place, face: Face, width: number, out: Piece[], boxes: Element[]) {
    const box = deep(el, 'txbxContent');
    if (box) {
      this.issues.add('boxes');
      boxes.push(box);
      return;
    }
    if (el.localName === 'object') this.issues.add('objects');
    const image = deep(el, 'imagedata');
    if (!image) {
      // La línea separadora de siempre es un dibujo más, sin nada que leer.
      if (el.localName !== 'object') this.issues.add('shapes');
      return;
    }
    const found = await this.#photo(place.part, attr(image, 'id'));
    if (!found) return;
    const style = image.parentElement?.getAttribute('style') ?? '';
    const size = (name: string) => points(new RegExp(`(?:^|;)\\s*${name}:\\s*([\\d.]+[a-z]*)`).exec(style)?.[1], 1);
    const data = this.#data.get(found.file)!;
    const w = size('width') || data.width * 0.75;
    this.#place(found, w, size('height') || (w * data.height) / data.width, [0, 0, 0, 0], 0, face, width, place, out);
  }

  /** Reparte un párrafo en líneas. */
  #lines(pieces: Piece[], look: ParaLook, width: number, face: Face, label: Piece[]): Line[] {
    const left = look.left ?? 0;
    const full = Math.max(12, width - left - (look.right ?? 0));
    const hang = look.first ?? 0;
    const lines: Line[] = [];
    let line!: Line;
    const open = () => {
      const x = lines.length === 0 && label.length === 0 ? Math.max(-left, Math.min(hang, full - 12)) : 0;
      line = { pieces: [], x: left + x, w: 0, room: full - x, h: 0, ascent: 0, last: false };
    };
    const close = (last: boolean) => {
      while (!last && line.pieces.at(-1)?.kind === 'space') line.w -= line.pieces.pop()!.w;
      line.last = last;
      let natural = 0;
      for (const piece of line.pieces.length ? line.pieces : [{ face, photo: undefined } as Piece]) {
        const h = piece.photo ? piece.photo.h : piece.face.line;
        line.ascent = Math.max(line.ascent, piece.photo ? piece.photo.h : piece.face.ascent);
        natural = Math.max(natural, h);
      }
      const asked = look.line ?? 240;
      const photo = line.pieces.some((p) => p.photo);
      line.h =
        look.rule === 'exact' && !photo
          ? Math.max(1, asked / 20)
          : look.rule === 'atLeast' || look.rule === 'exact'
            ? Math.max(natural, asked / 20)
            : natural * Math.max(0.1, asked / 240);
      line.ascent += line.h - natural;
      lines.push(line);
      open();
    };
    open();
    if (label.length) {
      // El número cuelga a la izquierda; si es más ancho que el hueco, empuja.
      const size = label.reduce((sum, p) => sum + p.w, 0);
      const start = Math.max(-left, Math.min(hang, full - 12));
      const gap = Math.max(hang < 0 ? -start : 0, size + 4);
      line.x = left + start;
      line.room = full - start;
      line.pieces.push(...label, { kind: 'tab', face, w: gap - size });
      line.w = gap;
    }
    const tabs = (look.tabs ?? []).filter((tab) => tab.kind !== 'clear').sort((a, b) => a.at - b.at);

    for (let i = 0; i < pieces.length; ) {
      const piece = pieces[i];
      if (piece.kind === 'break' || piece.kind === 'page') {
        close(true);
        if (piece.kind === 'page') line.newPage = true;
        i++;
        continue;
      }
      if (piece.kind === 'tab') {
        const at = line.x + line.w;
        let stop: Tab | undefined = tabs.find((tab) => tab.at > at + 0.5);
        if (hang < 0 && at < left - 0.5 && (!stop || stop.at > left)) stop = { at: left, kind: 'left', dots: false };
        stop ??= { at: (Math.floor((at + 0.5) / this.#word.tabEvery) + 1) * this.#word.tabEvery, kind: 'left', dots: false };
        let after = 0;
        if (stop.kind !== 'left') {
          for (let k = i + 1; k < pieces.length && !['tab', 'break', 'page'].includes(pieces[k].kind); k++) after += pieces[k].w;
          if (stop.kind === 'center') after /= 2;
        }
        const end = Math.min(stop.at, line.x + line.room);
        line.pieces.push({ ...piece, w: Math.max(2, end - at - after), dots: stop.dots });
        line.w += line.pieces.at(-1)!.w;
        i++;
        continue;
      }
      // Lo que no se puede separar: una palabra, aunque cambie de aspecto.
      let end = i;
      let w = 0;
      do w += pieces[end].w;
      while (!pieces[end++].split && end < pieces.length && !['space', 'tab', 'break', 'page'].includes(pieces[end].kind));
      if (piece.kind !== 'space' && line.w + w > line.room + 0.01) {
        if (line.pieces.some((p) => p.kind !== 'tab')) {
          close(false);
          continue;
        }
        if (piece.glyphs && piece.glyphs.length > 1 && piece.w > line.room) {
          // Una palabra más ancha que la página: se corta por donde llegue.
          const { font, size, squeeze, spacing } = piece.face;
          const chars = [...piece.text!];
          let fits = 0;
          let taken = 0;
          for (; fits < piece.glyphs.length; fits++) {
            const step = font.width(piece.glyphs[fits]) * size * squeeze + spacing;
            if (fits > 0 && line.w + taken + step > line.room) break;
            taken += step;
          }
          if (fits < piece.glyphs.length) {
            const head = { ...piece, glyphs: piece.glyphs.slice(0, fits), text: chars.slice(0, fits).join(''), w: taken, split: true };
            const tail = { ...piece, glyphs: piece.glyphs.slice(fits), text: chars.slice(fits).join(''), w: piece.w - taken };
            line.pieces.push(head);
            line.w += taken;
            pieces = [...pieces.slice(0, i), tail, ...pieces.slice(i + 1)];
            close(false);
            continue;
          }
        } else if (end > i + 1) {
          end = i + 1;
          w = piece.w;
        }
      }
      for (; i < end; i++) line.pieces.push(pieces[i]);
      line.w += w;
    }
    close(true);
    // Un salto de página al final no deja una línea vacía detrás.
    if (lines.length > 1 && lines.at(-1)!.newPage && lines.at(-1)!.pieces.length === 0) lines.at(-1)!.h = 0;
    return lines;
  }

  /** Pone las palabras en el orden en que se ven, si las hay de derecha a izquierda. */
  #order(pieces: Piece[], rtl: boolean): Piece[] {
    if (!rtl && !pieces.some((p) => p.rtl)) return pieces;
    const side = pieces.map((p) => (p.rtl ? true : p.kind === 'text' && /[\p{L}\p{N}]/u.test(p.text!) ? false : null));
    const known = side.map((s, i) => {
      if (s !== null) return s;
      const before = side.slice(0, i).reverse().find((x) => x !== null);
      const after = side.slice(i).find((x) => x !== null);
      return before === after && before !== undefined && before !== null ? before : rtl;
    });
    const groups: { rtl: boolean; items: Piece[] }[] = [];
    pieces.forEach((piece, i) => {
      if (groups.at(-1)?.rtl !== known[i]) groups.push({ rtl: known[i], items: [] });
      groups.at(-1)!.items.push(piece);
    });
    if (rtl) groups.reverse();
    return groups.flatMap((g) => (g.rtl ? g.items.reverse() : g.items));
  }

  #drawLine(line: Line, look: ParaLook, page: Page, left: number, top: number) {
    const base = top - line.ascent;
    let x = left + line.x;
    const free = line.room - line.w;
    const rtl = look.rtl ?? false;
    let align = look.align ?? 'left';
    if (rtl) align = { left: 'right', start: 'right', right: 'left', end: 'left' }[align] ?? align;
    let extra = 0;
    if (align === 'center') x += free / 2;
    else if (align === 'right' || align === 'end') x += free;
    else if ((align === 'both' || align === 'distribute') && !line.last && free > 0) {
      const from = lastTab(line.pieces) + 1;
      const spaces = line.pieces.slice(from).filter((p) => p.kind === 'space').length;
      if (spaces) extra = free / spaces;
      else if (rtl) x += free;
    } else if (rtl && align === 'both') x += free;

    let text = null as { face: Face; x: number; hex: string } | null;
    const flush = () => {
      if (!text) return;
      const { face } = text;
      const squeeze = face.squeeze === 1 ? '' : `${n2(face.squeeze * 100)} Tz `;
      const spacing = face.spacing ? `${n2(face.spacing / face.squeeze)} Tc ` : '';
      page.ops.push(
        `BT /${face.font.name} ${n2(face.size)} Tf ${squeeze}${spacing}${rgb(face.color)} rg ` +
          `1 0 0 1 ${n2(text.x)} ${n2(base + face.rise)} Tm <${text.hex}> Tj` +
          `${squeeze ? ' 100 Tz' : ''}${spacing ? ' 0 Tc' : ''} ET`,
      );
      text = null;
    };
    let fromTab = lastTab(line.pieces);
    const ordered = this.#order(line.pieces, rtl);
    if (ordered !== line.pieces) fromTab = -1;
    for (const [i, piece] of ordered.entries()) {
      const { face } = piece;
      const w = piece.w + (piece.kind === 'space' && i > fromTab ? extra : 0);
      if (face.back && piece.kind !== 'photo') {
        flush();
        page.ops.push(`${rgb(face.back)} rg ${n2(x)} ${n2(top - line.h)} ${n2(w)} ${n2(line.h)} re f`);
      }
      if (piece.glyphs) {
        if (text?.face !== face) flush();
        text ??= { face, x, hex: '' };
        for (const glyph of piece.glyphs) text.hex += hex4(glyph);
        if (w !== piece.w) flush();
      } else {
        flush();
        if (piece.stamp) this.#drawStamp(piece, page, x, base + face.rise);
        else if (piece.photo) this.#drawPhoto(piece, page, x, base);
        else if (piece.dots && w > 6) {
          const dot = face.font.glyph(0x2e)!;
          if (!face.font.used.has(dot)) face.font.used.set(dot, '.');
          const step = face.font.width(dot) * face.size * face.squeeze;
          const count = Math.max(0, Math.floor((w - 4) / step));
          text = { face, x: x + w - 2 - count * step, hex: hex4(dot).repeat(count) };
          flush();
        }
      }
      const rule = (y: number) =>
        page.ops.push(`${rgb(face.color)} rg ${n2(x)} ${n2(y)} ${n2(w)} ${n2(Math.max(0.4, face.size / 18))} re f`);
      if (piece.kind === 'text' || piece.kind === 'space' || piece.kind === 'stamp') {
        if (face.underline) rule(base + face.rise - face.size * 0.13);
        if (face.strike) rule(base + face.rise + face.size * 0.27);
      }
      if (face.link) {
        const box = [x, base - face.size * 0.22, x + w, base + (piece.photo?.h ?? face.size * 0.9)].map(n2).join(' ');
        const uri = face.link.replace(/[\\()]/g, '\\$&').replace(/[^\x20-\x7e]/g, '');
        page.links.push(
          `/Type /Annot /Subtype /Link /Rect [${box}] /Border [0 0 0] /A << /S /URI /URI (${uri}) >>`,
        );
      }
      x += w;
    }
    flush();
  }

  #drawStamp(piece: Piece, page: Page, x: number, y: number) {
    const stamp = piece.stamp!;
    const { size } = piece.face;
    const wide = stamp.advance ? (piece.w - piece.face.spacing) / stamp.advance : size;
    page.ops.push(
      `q ${n2(stamp.w * wide)} 0 0 ${n2(stamp.h * size)} ${n2(x + stamp.x * wide)} ${n2(y + stamp.y * size)} cm /${stamp.name} Do Q`,
    );
    // Encima va el mismo texto, invisible: así se selecciona y se encuentra.
    // Signo a signo y como se ve, que es como lo esperan los lectores de PDF.
    const marks = [...SEGMENTS.segment(piece.text!)].map((s) => s.segment);
    if (piece.rtl) marks.reverse();
    let hex = '';
    for (const mark of marks) {
      let id = this.#hidden.get(mark);
      if (id === undefined) {
        if (this.#hidden.size >= 65_000) return;
        this.#hidden.set(mark, (id = this.#hidden.size + 1));
      }
      hex += hex4(id);
    }
    const scale = (piece.w / size / marks.length) * 100;
    page.ops.push(`BT /Hidden ${n2(size)} Tf 3 Tr ${n2(scale)} Tz 1 0 0 1 ${n2(x)} ${n2(y)} Tm <${hex}> Tj 0 Tr 100 Tz ET`);
  }

  #drawPhoto(piece: Piece, page: Page, x: number, y: number) {
    const { photo, h, crop, turn } = piece.photo!;
    const [l, up, r, down] = crop;
    const w = piece.w;
    const fullW = w / (1 - l - r);
    const fullH = h / (1 - up - down);
    const angle = (-turn * Math.PI) / 180;
    const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
    page.ops.push(
      `q ${[cos, sin, -sin, cos].map((v) => v.toFixed(5)).join(' ')} ${n2(x + w / 2)} ${n2(y + h / 2)} cm ` +
        `${n2(-w / 2)} ${n2(-h / 2)} ${n2(w)} ${n2(h)} re W n ` +
        `${n2(fullW)} 0 0 ${n2(fullH)} ${n2(-w / 2 - l * fullW)} ${n2(-h / 2 - down * fullH)} cm /${photo.name} Do Q`,
    );
  }

  /** Suma uno a su lista y devuelve el número o la viñeta, ya medidos. */
  async #label(look: ParaLook, base: RunLook): Promise<Piece[]> {
    const levels = this.#word.list(look.list);
    const at = look.level ?? 0;
    const level = levels?.[at];
    if (!levels || !level) return [];
    let counts = this.#counts.get(look.list!);
    if (!counts) this.#counts.set(look.list!, (counts = []));
    counts[at] = (counts[at] ?? level.start - 1) + 1;
    counts.length = at + 1;
    if (level.format === 'none') return [];
    let text = level.text;
    if (level.format === 'bullet') {
      const code = text.codePointAt(0) ?? 0;
      const odd = /symbol|wingdings|webdings/i.test(level.run.font ?? '') || (code >= 0xf000 && code < 0xf100);
      if (odd) text = symbol(code) ?? '•';
    } else {
      text = text.replace(/%([1-9])/g, (_, d: string) => {
        const k = +d - 1;
        return numeral(counts[k] ?? levels[k]?.start ?? 1, levels[k]?.format ?? 'decimal');
      });
    }
    if (!text) return [];
    const font = /symbol|wingdings|webdings/i.test(level.run.font ?? '') ? base.font : (level.run.font ?? base.font);
    const out: Piece[] = [];
    this.#shape(text, await this.#face({ ...base, underline: false, ...level.run, font }), out);
    return out;
  }

  async #paragraph(p: Element, place: Place, width: number, state: FlowState): Promise<Atom[]> {
    const own = kid(p, 'pPr');
    const id = val(own, 'pStyle') ?? this.#word.defaultStyle;
    const style = this.#word.style(id);
    const direct = this.#word.para(own);
    let look: ParaLook = { ...this.#word.base.para, ...place.para, ...style.para };
    const listed = direct.list ?? look.list;
    const level = this.#word.list(listed)?.[direct.level ?? look.level ?? 0];
    if (level && (direct.list !== undefined || style.list)) look = { ...look, ...level.para };
    const tabs = [...(look.tabs ?? []), ...(direct.tabs ?? [])];
    const gone = tabs.filter((tab) => tab.kind === 'clear').map((tab) => Math.round(tab.at));
    look = { ...look, ...direct, list: listed, tabs: tabs.filter((tab) => !gone.includes(Math.round(tab.at))) };
    const base: RunLook = { ...this.#word.base.run, ...place.run, ...style.run };
    const mark = { ...base, ...this.#word.run(kid(own, 'rPr')) };

    const boxes: Element[] = [];
    const inside = Math.max(12, width - (look.left ?? 0) - (look.right ?? 0));
    const label = await this.#label(look, mark);
    const pieces = await this.#content(p, base, place, inside, boxes);
    const face = await this.#face(mark);
    const lines = this.#lines(pieces, look, width, face, label);

    const snug = look.snug && state.style === id;
    const before = snug ? 0 : Math.max(0, look.before ?? 0);
    const after = Math.max(0, look.after ?? 0);
    // Word no suma los dos espacios: deja el mayor.
    const gap = Math.max(snug ? 0 : state.after, before);
    state.after = after;
    state.style = id;

    const sides = look.borders ?? {};
    const atoms = lines.map((line, i): Atom => {
      const first = i === 0;
      const last = i === lines.length - 1;
      return {
        h: line.h,
        gap: first ? gap : 0,
        newPage: line.newPage || (first && look.newPage),
        // Ni la primera línea sola abajo, ni la última sola arriba.
        keep:
          (last ? look.keepNext : look.keepLines || look.keepNext || first || i === lines.length - 2) &&
          !lines[i + 1]?.newPage,
        draw: (page, x, y) => {
          const l = x + Math.min(look.left ?? 0, (look.left ?? 0) + Math.min(0, look.first ?? 0));
          const r = x + width - (look.right ?? 0);
          if (look.back) {
            page.ops.push(`${rgb(look.back)} rg ${n2(l)} ${n2(y - line.h)} ${n2(r - l)} ${n2(line.h)} re f`);
          }
          this.#drawLine(line, look, page, x, y);
          if (first) edge(page, sides.top, l, y + 1, r, y + 1);
          if (last) edge(page, sides.bottom, l, y - line.h - 1, r, y - line.h - 1);
          edge(page, sides.left, l - 4, y, l - 4, y - line.h);
          edge(page, sides.right, r + 4, y, r + 4, y - line.h);
        },
      };
    });
    if (boxes.length) {
      for (const box of boxes) atoms.push(...(await this.flow(box, { ...place, depth: place.depth + 1 }, width, state)));
    }
    return atoms;
  }

  // ── Tablas ────────────────────────────────────────────────────────────

  async #table(table: Element, place: Place, width: number): Promise<Atom[]> {
    const props = kid(table, 'tblPr');
    const style = this.#word.table(val(props, 'tblStyle'));
    const looks = [...style.table, ...(props ? [props] : [])];
    const frame = Object.assign({}, ...looks.map((look) => borders(kid(look, 'tblBorders')))) as ReturnType<typeof borders>;
    const margin: Record<string, number> = { left: 5.4, right: 5.4, top: 0, bottom: 0 };
    const pads = (el: Element | undefined, into: Record<string, number>) => {
      for (const side of el?.children ?? []) {
        const name = { start: 'left', end: 'right' }[side.localName] ?? side.localName;
        into[name] = Math.max(0, Math.min(100, points(attr(side, 'w')) ?? into[name] ?? 0));
      }
    };
    for (const look of looks) pads(kid(look, 'tblCellMar'), margin);

    const rows = content(table, 'tr');
    const cellsOf = (row: Element) => content(row, 'tc');
    const span = (cell: Element) => Math.max(1, Math.min(200, Math.round(parseFloat(val(kid(cell, 'tcPr'), 'gridSpan') ?? '1')) || 1));
    let grid = kids(kid(table, 'tblGrid'), 'gridCol').map((col) => Math.max(0, points(attr(col, 'w')) ?? 0));
    const columns = Math.min(400, Math.max(1, ...rows.map((row) => cellsOf(row).reduce((sum, cell) => sum + span(cell), 0))));
    while (grid.length < columns) grid.push(0);
    if (grid.some((w) => w < 1)) {
      // Sin medidas, o a medias: se reparte lo que queda.
      const known = grid.reduce((sum, w) => sum + w, 0);
      const empty = grid.filter((w) => w < 1).length;
      const each = Math.max(12, (width - known) / empty);
      grid = grid.map((w) => (w < 1 ? each : w));
    }
    const asked = kid(props, 'tblW');
    let total = grid.reduce((sum, w) => sum + w, 0);
    const percent = attr(asked, 'type') === 'pct' ? parseFloat(attr(asked, 'w') ?? '') : NaN;
    const goal = percent > 0 ? (width * Math.min(5000, /%$/.test(attr(asked, 'w')!) ? percent * 50 : percent)) / 5000 : total;
    const scale = Math.min(goal, width + (this.#word.old ? margin.left + margin.right : 0)) / total;
    grid = grid.map((w) => w * scale);
    total *= scale;
    const align = val(props, 'jc');
    const shift =
      align === 'center' ? (width - total) / 2
        : align === 'right' || align === 'end' ? width - total
          : (points(attr(kid(props, 'tblInd'), 'w')) ?? 0) - (this.#word.old ? margin.left : 0);

    const tblLook = kid(props, 'tblLook');
    const bits = parseInt(attr(tblLook, 'val') ?? '', 16);
    const wants = (name: string, bit: number) => {
      const said = attr(tblLook, name);
      return said !== undefined ? ['1', 'true', 'on'].includes(said) : Number.isFinite(bits) ? (bits & bit) !== 0 : false;
    };
    const uses = {
      firstRow: wants('firstRow', 0x20),
      lastRow: wants('lastRow', 0x40),
      firstCol: wants('firstColumn', 0x80),
      lastCol: wants('lastColumn', 0x100),
      bands: tblLook ? !wants('noHBand', 0x200) : false,
    };

    const out: Atom[] = [];
    const heads: Atom[] = [];
    let heading = true;
    for (const [r, row] of rows.entries()) {
      await this.#breathe();
      const rowProps = kid(row, 'trPr');
      const before = Math.max(0, Math.min(columns, Math.round(parseFloat(val(rowProps, 'gridBefore') ?? '0')) || 0));
      const height = points(val(rowProps, 'trHeight')) ?? 0;
      let column = before;
      const cells: Cell[] = [];
      const list = cellsOf(row);
      for (const [c, cell] of list.entries()) {
        const cellProps = kid(cell, 'tcPr');
        const many = span(cell);
        const x = grid.slice(0, column).reduce((sum, w) => sum + w, 0);
        const w = grid.slice(column, column + many).reduce((sum, v) => sum + v, 0);
        const parts = ['wholeTable'];
        const banded = r - (uses.firstRow ? 1 : 0);
        if (uses.bands && banded >= 0) parts.push(banded % 2 ? 'band2Horz' : 'band1Horz');
        if (uses.firstCol && c === 0) parts.push('firstCol');
        if (uses.lastCol && c === list.length - 1) parts.push('lastCol');
        if (uses.lastRow && r === rows.length - 1) parts.push('lastRow');
        if (uses.firstRow && r === 0) parts.push('firstRow');
        const run = { ...style.run };
        const para = { ...style.para };
        let back: string | undefined;
        const merged = attr(kid(cellProps, 'vMerge'), 'val');
        const joined = kid(cellProps, 'vMerge') !== undefined;
        const below = joined && content(rows[r + 1], 'tc').some((next) => {
          const merge = kid(kid(next, 'tcPr'), 'vMerge');
          return merge && attr(merge, 'val') !== 'restart' && this.#column(next, rows[r + 1], span) === column;
        });
        const sides: Cell['sides'] = {
          left: column === 0 ? frame.left : frame.insideV,
          right: column + many >= columns ? frame.right : frame.insideV,
          top: r === 0 ? frame.top : frame.insideH,
          bottom: r === rows.length - 1 ? frame.bottom : frame.insideH,
        };
        for (const part of parts.flatMap((name) => style.parts.get(name) ?? [])) {
          Object.assign(run, this.#word.run(kid(part, 'rPr')));
          Object.assign(para, this.#word.para(kid(part, 'pPr')));
          back = shade(kid(part, 'tcPr')) ?? back;
          const own = borders(kid(kid(part, 'tcPr'), 'tcBorders'));
          for (const side of ['left', 'right', 'top', 'bottom'] as const) if (side in own) sides[side] = own[side];
        }
        const shd = kid(cellProps, 'shd');
        if (shd) back = shade(cellProps);
        const own = borders(kid(cellProps, 'tcBorders'));
        for (const side of ['left', 'right', 'top', 'bottom'] as const) if (side in own) sides[side] = own[side];
        if (joined && merged !== 'restart') sides.top = null;
        if (below) sides.bottom = null;
        const pad = { ...margin };
        pads(kid(cellProps, 'tcMar'), pad);
        const state: FlowState = { after: 0, style: '' };
        const atoms = await this.flow(
          cell,
          { ...place, run: { ...place.run, ...run }, para: { ...place.para, ...para }, depth: place.depth + 1 },
          Math.max(12, w - pad.left - pad.right),
          state,
        );
        // Dentro de una celda, el espacio de arriba y el de abajo sí cuentan.
        if (atoms[0]?.gap) {
          atoms.unshift({ h: atoms[0].gap, gap: 0 });
          atoms[1].gap = 0;
        }
        if (state.after) atoms.push({ h: state.after, gap: 0 });
        cells.push({ x, w, pad, atoms, back, sides, middle: val(cellProps, 'vAlign') ?? 'top' });
        column += many;
      }
      const atom = rowAtom(cells, shift, height, on(rowProps, 'cantSplit') ?? false);
      if (heading && on(rowProps, 'tblHeader') && rows.length > 1) heads.push(atom);
      else {
        heading = false;
        if (heads.length) atom.repeat = heads;
      }
      out.push(atom);
    }
    return out;
  }

  /** En qué columna empieza una celda. */
  #column(cell: Element, row: Element, span: (cell: Element) => number): number {
    let at = Math.round(parseFloat(val(kid(row, 'trPr'), 'gridBefore') ?? '0')) || 0;
    for (const other of content(row, 'tc')) {
      if (other === cell) return at;
      at += span(other);
    }
    return -1;
  }

  // ── Cuerpo ────────────────────────────────────────────────────────────

  /** Coloca lo que hay en `parent`, uno detrás de otro. */
  async flow(parent: Element, place: Place, width: number, state: FlowState = { after: 0, style: '' }): Promise<Atom[]> {
    const out: Atom[] = [];
    if (place.depth > 12) {
      // Cajas dentro de cajas sin fin: se queda solo el texto.
      this.issues.add('boxes');
      const pieces: Piece[] = [];
      const face = await this.#face(this.#word.base.run);
      this.#shape([...parent.getElementsByTagNameNS('*', 't')].map((e) => e.textContent).join(' '), face, pieces);
      for (const line of this.#lines(pieces, {}, width, face, [])) {
        out.push({ h: line.h, gap: 0, draw: (page, x, y) => this.#drawLine(line, {}, page, x, y) });
      }
      return out;
    }
    for (const el of blocks(parent)) {
      await this.#breathe();
      if (el.localName === 'p') out.push(...(await this.#paragraph(el, place, width, state)));
      else if (el.localName === 'tbl') {
        const rows = await this.#table(el, place, width);
        if (rows[0]) rows[0].gap = state.after;
        state.after = 0;
        state.style = '';
        out.push(...rows);
      }
    }
    return out;
  }

  #section(el: Element | undefined, last: Section | undefined, parts: Map<string, Part>): Section {
    const size = kid(el, 'pgSz');
    const margin = kid(el, 'pgMar');
    const side = (name: string, otherwise: number) => Math.abs(points(attr(margin, name)) ?? otherwise);
    const width = Math.max(100, Math.min(14_400, points(attr(size, 'w')) ?? 595.3));
    const height = Math.max(100, Math.min(14_400, points(attr(size, 'h')) ?? 841.9));
    const section: Section = {
      width,
      height,
      top: side('top', 72),
      bottom: side('bottom', 72),
      left: side('left', 72) + side('gutter', 0),
      right: side('right', 72),
      header: side('header', 36),
      footer: side('footer', 36),
      flows: val(el, 'type') === 'continuous' && last?.width === width && last.height === height,
      first: on(el, 'titlePg') ?? false,
      start: points(attr(kid(el, 'pgNumType'), 'start'), 1),
      roman: attr(kid(el, 'pgNumType'), 'fmt') ?? 'decimal',
      // Lo que no dice una sección lo hereda de la anterior.
      parts: new Map([...(last?.parts ?? []), ...parts]),
    };
    // Márgenes imposibles: que quede sitio para escribir.
    if (section.left + section.right > width - 36) section.left = section.right = Math.min(36, width / 8);
    if (section.top + section.bottom > height - 36) section.top = section.bottom = Math.min(36, height / 8);
    const columns = kid(el, 'cols');
    if ((parseFloat(attr(columns, 'num') ?? '1') || 1) > 1 || kids(columns, 'col').length > 1) this.issues.add('columns');
    return section;
  }

  async #parts(el: Element | undefined): Promise<Map<string, Part>> {
    const out = new Map<string, Part>();
    for (const ref of el?.children ?? []) {
      const kind = { headerReference: 'header', footerReference: 'footer' }[ref.localName];
      const relation = this.#word.body.relations.get(ref.getAttribute('r:id') ?? attr(ref, 'id') ?? '');
      if (!kind || !relation || relation.outside) continue;
      out.set(`${kind}-${attr(ref, 'type') ?? 'default'}`, await this.#word.part(relation.target));
    }
    return out;
  }

  /** El encabezado o el pie que toca en una página. */
  #band(page: Page, kind: 'header' | 'footer'): Part | undefined {
    const { section } = page;
    if (page.first && section.first) return section.parts.get(`${kind}-first`);
    if (this.#word.evenPages && page.number % 2 === 0) return section.parts.get(`${kind}-even`);
    return section.parts.get(`${kind}-default`);
  }

  async #bandAtoms(page: Page, kind: 'header' | 'footer', total: string): Promise<{ atoms: Atom[]; h: number }> {
    const part = this.#band(page, kind);
    if (!part) return { atoms: [], h: 0 };
    const { section } = page;
    const kept = new Map([...this.#counts].map(([id, counts]) => [id, [...counts]]));
    const state: FlowState = { after: 0, style: '' };
    const atoms = await this.flow(
      part.root,
      { part, depth: 0, height: section.height / 3, page: numeral(page.number, section.roman), pages: total },
      section.width - section.left - section.right,
      state,
    );
    this.#counts.clear();
    for (const [id, counts] of kept) this.#counts.set(id, counts);
    return { atoms, h: atoms.reduce((sum, atom, i) => sum + atom.h + (i ? atom.gap : 0), 0) + state.after };
  }

  async run(progress: (fraction: number) => void) {
    const body = kid(this.#word.body.root, 'body');
    if (!body) throw new ConvertError(t('El archivo está dañado o incompleto.'));
    // Cada sección termina en el párrafo que lleva sus medidas.
    const groups: { items: Element[]; props?: Element }[] = [{ items: [] }];
    for (const el of blocks(body)) {
      groups.at(-1)!.items.push(el);
      const props = el.localName === 'p' ? kid(kid(el, 'pPr'), 'sectPr') : undefined;
      if (props) {
        groups.at(-1)!.props = props;
        groups.push({ items: [] });
      }
    }
    groups.at(-1)!.props = kid(body, 'sectPr');
    const count = groups.reduce((sum, g) => sum + g.items.length, 0) || 1;

    let page!: Page;
    let y = 0;
    let floor = 0;
    let fresh = true;
    let section: Section | undefined;
    const open = async (next: Section, starts: boolean) => {
      if (this.pages.length >= LIMITS.pages) {
        throw new ConvertError(
          t('Ocupa más de {max} páginas, que es lo que cabe. Divídelo en partes.', { max: LIMITS.pages }),
        );
      }
      const number = starts && next.start !== undefined ? next.start : (this.pages.at(-1)?.number ?? 0) + 1;
      page = { ops: [], width: next.width, height: next.height, links: [], section: next, number, first: starts };
      this.pages.push(page);
      // Un encabezado alto baja el texto, y un pie alto lo sube.
      const head = await this.#bandAtoms(page, 'header', '99');
      const foot = await this.#bandAtoms(page, 'footer', '99');
      const most = next.height / 3;
      y = next.height - Math.max(next.top, head.h ? Math.min(most, next.header + head.h) : 0);
      floor = Math.max(next.bottom, foot.h ? Math.min(most, next.footer + foot.h) : 0);
      fresh = true;
    };
    const put = async (atoms: Atom[], now: Section) => {
      // Lo que hace falta para empezar cada trozo sin separarlo de lo suyo.
      const needs = new Array<number>(atoms.length);
      for (let i = atoms.length - 1; i >= 0; i--) {
        const next = atoms[i + 1];
        const follows = next && (next.cut ? Math.min(next.h, 30) : needs[i + 1]);
        needs[i] = atoms[i].h + (atoms[i].keep && next && !next.newPage ? next.gap + follows : 0);
      }
      for (let i = 0; i < atoms.length; i++) {
        let atom = atoms[i];
        await this.#breathe();
        if (atom.newPage && !fresh) await open(now, false);
        for (;;) {
          const gap = fresh ? (this.pages.length === 1 ? atom.gap : 0) : atom.gap;
          const room = y - floor - gap;
          const need = needs[i] <= (now.height - now.top - now.bottom) * 0.9 ? needs[i] : atom.h;
          if ((atom.cut ? atom.h : need) <= room + 0.5) {
            y -= gap;
            atom.draw?.(page, now.left, y);
            y -= atom.h;
            if (atom.h) fresh = false;
            break;
          }
          const halves = atom.cut?.(room);
          if (halves) {
            y -= gap;
            halves[0].draw?.(page, now.left, y);
            atom = { ...halves[1], gap: 0, repeat: atom.repeat };
            fresh = false;
          } else if (fresh) {
            // No cabe ni en una página vacía: se pone igual antes que perderlo.
            atom.draw?.(page, now.left, y);
            y = floor;
            fresh = false;
            break;
          }
          await open(now, false);
          const heads = atom.repeat ?? [];
          const tall = heads.reduce((sum, head) => sum + head.h, 0);
          if (tall && tall < (y - floor) / 2) {
            for (const head of heads) {
              head.draw?.(page, now.left, y);
              y -= head.h;
            }
            fresh = false;
          }
          needs[i] = atom.h;
        }
      }
    };

    let done = 0;
    const state: FlowState = { after: 0, style: '' };
    for (const group of groups) {
      if (group.items.length === 0 && group !== groups[0] && !group.props) continue;
      section = this.#section(group.props, section, await this.#parts(group.props));
      if (!page || !section.flows) {
        if (group.items.length === 0 && page) continue;
        await open(section, true);
        state.after = 0;
      }
      const width = section.width - section.left - section.right;
      const place: Place = { part: this.#word.body, depth: 0, height: section.height - section.top - section.bottom };
      // Los que no se separan del siguiente esperan a tenerlo.
      let waiting: Atom[] = [];
      for (const el of group.items) {
        const holder = { children: [el] as unknown as HTMLCollection } as Element;
        waiting.push(...(await this.flow(holder, place, width, state)));
        done++;
        if (waiting.at(-1)?.keep && waiting.length < 200) continue;
        await put(waiting, section);
        waiting = [];
        progress(done / count);
      }
      await put(waiting, section);
    }

    if (this.#notes.length) {
      const place = { depth: 0, height: section!.height - section!.top - section!.bottom };
      const width = section!.width - section!.left - section!.right;
      const title: Piece[] = [];
      const face = await this.#face({ ...this.#word.base.run, bold: true });
      this.#shape(t('Notas'), face, title);
      const line = this.#lines(title, {}, width, face, [])[0];
      await put([{ h: line.h + 6, gap: 24, keep: true, draw: (p, x, at) => {
        edge(p, { width: 0.5, color: '808080' }, x, at + 6, x + width, at + 6);
        this.#drawLine(line, {}, p, x, at);
      } }], section!);
      // Una nota puede llevar otra, así que la lista crece mientras se recorre.
      for (let i = 0; i < this.#notes.length && i < 5000; i++) {
        const part = this.#notes[i];
        const number: Piece[] = [];
        const small = await this.#face({ ...this.#word.base.run, size: 9 });
        this.#shape(String(i + 1), small, number);
        const mark = this.#lines(number, {}, 24, small, [])[0];
        const atoms = await this.flow(part.root, { ...place, part, run: { size: 9 } }, width - 24);
        const moved = atoms.map((atom, k): Atom => ({
          ...atom,
          cut: undefined,
          draw: (p, x, at) => {
            if (k === 0) this.#drawLine(mark, {}, p, x, at);
            atom.draw?.(p, x + 24, at);
          },
        }));
        await put(moved, section!);
      }
    }

    // Los encabezados van al final, cuando ya se sabe cuántas páginas son.
    const total = String(this.pages.length);
    for (const each of this.pages) {
      const { section: s } = each;
      const draw = (atoms: Atom[], from: number) => {
        let at = from;
        for (const [i, atom] of atoms.entries()) {
          if (i) at -= atom.gap;
          atom.draw?.(each, s.left, at);
          at -= atom.h;
        }
      };
      draw((await this.#bandAtoms(each, 'header', total)).atoms, s.height - s.header);
      const foot = await this.#bandAtoms(each, 'footer', total);
      draw(foot.atoms, s.footer + foot.h);
    }
  }

  /** Si no hay nada que ver en ninguna página. */
  get empty() {
    return this.pages.every((page) => page.ops.length === 0);
  }

  async write(title: string, progress: (fraction: number) => void): Promise<Blob> {
    const pdf = new PdfFile();
    const tree = pdf.reserve();
    const fonts: string[] = [];
    for (const font of this.#fonts.values()) {
      if (font.used.size) fonts.push(`/${font.name} ${await font.write(pdf)} 0 R`);
    }
    if (this.#hidden.size) {
      const texts = new Map([...this.#hidden].map(([text, id]) => [id, text]));
      fonts.push(`/Hidden ${await writeFont(pdf, 'FriendzzHidden', '', texts)} 0 R`);
    }
    const images = new Map<string, string>();
    for (const photo of this.#photos.values()) {
      if (photo) images.set(photo.name, `/${photo.name} ${writePicture(pdf, this.#data.get(photo.file)!)} 0 R`);
    }
    let done = 0;
    for (const stamp of this.#stamps.values()) {
      await this.#breathe();
      const size = `/Type /XObject /Subtype /Image /BitsPerComponent 8 /Filter /FlateDecode`;
      const mask = pdf.object(
        `${size} /ColorSpace /DeviceGray /Width ${stamp.width} /Height ${stamp.height}`,
        await deflate(stamp.alpha),
      );
      // De un solo color, basta un punto de él recortado con la forma.
      const ink = stamp.rgb ?? new Uint8Array([0, 2, 4].map((i) => parseInt(stamp.color.slice(i, i + 2), 16)));
      const [w, h] = stamp.rgb ? [stamp.width, stamp.height] : [1, 1];
      const id = pdf.object(`${size} /ColorSpace /DeviceRGB /Width ${w} /Height ${h} /SMask ${mask} 0 R`, await deflate(ink));
      images.set(stamp.name, `/${stamp.name} ${id} 0 R`);
      progress((++done / this.#stamps.size) * 0.5);
    }
    const letters = pdf.object(fonts.join(' '));
    const pages: number[] = [];
    for (const page of this.pages) {
      await this.#breathe();
      const ops = page.ops.join('\n');
      const used = new Set([...ops.matchAll(/\/([SI]\d+) Do/g)].map((m) => m[1]));
      const drawn = [...used].map((name) => images.get(name)).join(' ');
      const links = page.links.map((link) => `${pdf.object(link)} 0 R`).join(' ');
      const content = pdf.object('/Filter /FlateDecode', await deflate(ops));
      pages.push(
        pdf.object(
          `/Type /Page /Parent ${tree} 0 R /MediaBox [0 0 ${n2(page.width)} ${n2(page.height)}] ` +
            `/Resources << /Font ${letters} 0 R /XObject << ${drawn} >> >> /Contents ${content} 0 R` +
            (links ? ` /Annots [${links}]` : ''),
        ),
      );
      progress(0.5 + (pages.length / this.pages.length) * 0.5);
    }
    pdf.object(`/Type /Pages /Count ${pages.length} /Kids [${pages.map((id) => `${id} 0 R`).join(' ')}]`, undefined, tree);
    const lang = /^[a-z]{2,3}(-[a-z0-9]{2,8})*$/i.test(this.#word.lang) ? ` /Lang (${this.#word.lang})` : '';
    const root = pdf.object(`/Type /Catalog /Pages ${tree} 0 R${lang}`);
    // Ni autor ni fechas: solo el nombre que ya tiene el archivo.
    return pdf.finish(root, pdf.object(`/Title ${pdfText(title)}`));
  }
}

const SEGMENTS = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

interface FlowState {
  /** Espacio que pidió debajo el párrafo anterior. */
  after: number;
  style: string;
}

interface Cell {
  x: number;
  w: number;
  pad: Record<string, number>;
  atoms: Atom[];
  back?: string;
  sides: Partial<Record<'left' | 'right' | 'top' | 'bottom', Border | null>>;
  middle: string;
}

function edge(page: Page, border: Border | null | undefined, x1: number, y1: number, x2: number, y2: number) {
  if (!border) return;
  page.ops.push(`${rgb(border.color)} RG ${n2(border.width)} w ${n2(x1)} ${n2(y1)} m ${n2(x2)} ${n2(y2)} l S`);
}

const lastTab = (pieces: Piece[]) => pieces.map((p) => p.kind).lastIndexOf('tab');

const tall = (atoms: Atom[]) => atoms.reduce((sum, atom, i) => sum + atom.h + (i ? atom.gap : 0), 0);

function rowAtom(cells: Cell[], shift: number, least: number, whole: boolean): Atom {
  const inner = (cell: Cell) => tall(cell.atoms) + cell.pad.top + cell.pad.bottom;
  const h = Math.max(1, least, ...cells.map(inner));
  return {
    h,
    gap: 0,
    draw(page, left, y) {
      for (const cell of cells) {
        const x = left + shift + cell.x;
        if (cell.back) page.ops.push(`${rgb(cell.back)} rg ${n2(x)} ${n2(y - h)} ${n2(cell.w)} ${n2(h)} re f`);
      }
      for (const cell of cells) {
        const x = left + shift + cell.x;
        const spare = h - inner(cell);
        let at = y - cell.pad.top - (cell.middle === 'center' ? spare / 2 : cell.middle === 'bottom' ? spare : 0);
        for (const [i, atom] of cell.atoms.entries()) {
          if (i) at -= atom.gap;
          atom.draw?.(page, x + cell.pad.left, at);
          at -= atom.h;
        }
        const { sides, w } = cell;
        edge(page, sides.top, x, y, x + w, y);
        edge(page, sides.bottom, x, y - h, x + w, y - h);
        edge(page, sides.left, x, y, x, y - h);
        edge(page, sides.right, x + w, y, x + w, y - h);
      }
    },
    cut(room) {
      // Una fila que pide ir entera solo se parte si no cabe en una página.
      if (whole && h < 500) return null;
      let moved = false;
      const rest: Cell[] = [];
      const first = cells.map((cell): Cell => {
        const space = room - cell.pad.top - cell.pad.bottom;
        const taken: Atom[] = [];
        let used = 0;
        let i = 0;
        for (; i < cell.atoms.length; i++) {
          const atom = cell.atoms[i];
          const gap = i ? atom.gap : 0;
          if (used + gap + atom.h <= space) {
            taken.push(atom);
            used += gap + atom.h;
            continue;
          }
          const halves = atom.cut?.(space - used - gap);
          if (halves) {
            taken.push({ ...halves[0], gap: atom.gap });
            rest.push({ ...cell, atoms: [halves[1], ...cell.atoms.slice(i + 1)] });
            moved = true;
            return { ...cell, atoms: taken };
          }
          break;
        }
        if (taken.length) moved = true;
        rest.push({ ...cell, atoms: cell.atoms.slice(i) });
        return { ...cell, atoms: taken };
      });
      // Si una celda con texto no puede poner nada, mejor toda en la siguiente.
      if (!moved || first.some((cell, i) => cells[i].atoms.length > 0 && cell.atoms.length === 0)) return null;
      const top = rowAtom(first, shift, 0, false);
      return [top, rowAtom(rest, shift, Math.max(0, least - top.h), false)];
    },
  };
}

/** Los `name` de dentro, también los que van en un envoltorio. */
function content(parent: Element | undefined, name: string): Element[] {
  const out: Element[] = [];
  const walk = (el: Element | undefined, depth: number) => {
    for (const child of el?.children ?? []) {
      if (child.localName === name) out.push(child);
      else if (depth < 10 && /^(sdt|sdtContent|customXml|ins)$/.test(child.localName)) walk(child, depth + 1);
    }
  };
  walk(parent, 0);
  return out;
}

/** Los párrafos y tablas de `parent`, también los de controles y envoltorios. */
function blocks(parent: Element, depth = 0): Element[] {
  const out: Element[] = [];
  for (const el of parent.children) {
    const name = el.localName;
    if (name === 'p' || name === 'tbl') out.push(el);
    else if (name === 'AlternateContent') {
      const choice = kid(el, 'Choice') ?? kid(el, 'Fallback');
      if (choice && depth < 40) out.push(...blocks(choice, depth + 1));
    } else if (depth < 40 && !name.endsWith('Pr') && name !== 'del' && name !== 'moveFrom') {
      out.push(...blocks(el, depth + 1));
    }
  }
  return out;
}

function sniff(bytes: Uint8Array): Source | null {
  const start = String.fromCharCode(...bytes.subarray(0, 12));
  if (start.startsWith('\x89PNG')) return 'png';
  if (start.startsWith('\xff\xd8\xff')) return 'jpg';
  if (start.startsWith('GIF8')) return 'gif';
  if (start.startsWith('BM')) return 'bmp';
  if (start.startsWith('RIFF') && start.slice(8) === 'WEBP') return 'webp';
  return null;
}

export async function wordToPdf(
  file: Blob,
  title: string,
  progress: (fraction: number) => void,
  downloading: (busy: boolean) => void,
  signal: AbortSignal,
): Promise<WordPdf> {
  const word = await Word.open(file);
  stopIf(signal);
  const layout = new Layout(word, signal, downloading);
  await layout.run((f) => progress(f * 0.85));
  if (layout.empty) throw new ConvertError(t('El documento está vacío: no hay nada que poner en el PDF.'));
  const blob = await layout.write(title, (f) => progress(0.85 + f * 0.15));
  const list = (issues: Issue[]) =>
    new Intl.ListFormat(i18n.locale, { type: 'conjunction' }).format(issues.map(issueName));
  const found = [...layout.issues];
  const moved = found.filter((issue) => MOVED.includes(issue));
  const lost = found.filter((issue) => !MOVED.includes(issue));
  const notes: string[] = [];
  if (lost.length) notes.push(t('No salen en el PDF: {list}.', { list: list(lost) }));
  if (moved.length) notes.push(t('Puede verse distinto: {list}.', { list: list(moved) }));
  return { blob, pages: layout.pages.length, notes };
}
