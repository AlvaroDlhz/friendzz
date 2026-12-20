// Leer un .docx con su aspecto: estilos, listas, secciones y relaciones. Viene
// de cualquiera, así que nada de lo que dice se da por bueno: los números se
// acotan, lo que apunta fuera no se pide y lo que no se entiende se salta.
import { t } from '../i18n.svelte';
import { ConvertError } from './formats';
import { Zip } from './zip';

const broken = () => new ConvertError(t('El archivo está dañado o incompleto.'));

// ── XML ─────────────────────────────────────────────────────────────────

export const kid = (el: Element | undefined, name: string): Element | undefined => {
  for (const child of el?.children ?? []) if (child.localName === name) return child;
};
export const kids = (el: Element | undefined, name: string): Element[] =>
  [...(el?.children ?? [])].filter((child) => child.localName === name);
export const deep = (el: Element | undefined, name: string): Element | undefined =>
  el?.getElementsByTagNameNS('*', name)[0];

/** Un atributo, venga con el prefijo que venga. */
export function attr(el: Element | undefined, name: string): string | undefined {
  if (!el) return undefined;
  const usual = el.getAttribute(`w:${name}`) ?? el.getAttribute(name);
  if (usual !== null) return usual;
  for (const a of el.attributes) if (a.localName === name) return a.value;
}
export const val = (el: Element | undefined, name: string) => attr(kid(el, name), 'val');

/** Un interruptor: `<w:b/>` es sí, y `<w:b w:val="0"/>` es no. */
export function on(el: Element | undefined, name: string): boolean | undefined {
  const found = kid(el, name);
  if (!found) return undefined;
  return !['0', 'false', 'off', 'none'].includes(attr(found, 'val') ?? '1');
}

/** Una medida en puntos. Word las escribe en veinteavos, o con su unidad. */
export function points(value: string | undefined, per = 20): number | undefined {
  if (value === undefined) return undefined;
  const n = parseFloat(value);
  if (!Number.isFinite(n)) return undefined;
  const unit = /[a-z]+$/i.exec(value)?.[0];
  const pt = unit ? n * ({ pt: 1, in: 72, cm: 28.3465, mm: 2.83465, pc: 12, pi: 12 }[unit] ?? 1) : n / per;
  return Math.max(-20_000, Math.min(20_000, pt));
}

const whole = (value: string | undefined) => {
  const n = parseInt(value ?? '', 10);
  return Number.isFinite(n) ? n : undefined;
};

function parse(bytes: Uint8Array): Element {
  // Casi siempre UTF-8; alguna vez, UTF-16 con su marca.
  const wide = bytes[0] === 0xff && bytes[1] === 0xfe ? 'utf-16le' : bytes[0] === 0xfe && bytes[1] === 0xff ? 'utf-16be' : 'utf-8';
  const xml = new TextDecoder(wide).decode(bytes);
  // Word nunca lo escribe, y sirve para hacer crecer un texto sin fin.
  if (/<!DOCTYPE|<!ENTITY/i.test(xml)) throw broken();
  const doc = new DOMParser().parseFromString(xml, 'application/xml');
  if (doc.getElementsByTagName('parsererror').length) throw broken();
  return doc.documentElement;
}

// ── Aspecto ─────────────────────────────────────────────────────────────

/** El aspecto de un trozo de texto. */
export interface RunLook {
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  caps?: boolean;
  small?: boolean;
  hidden?: boolean;
  size?: number;
  color?: string;
  back?: string;
  font?: string;
  raise?: 'superscript' | 'subscript' | 'baseline';
  spacing?: number;
}

export interface Border {
  width: number;
  color: string;
}
type Side = 'top' | 'bottom' | 'left' | 'right';

export interface Tab {
  at: number;
  kind: 'left' | 'center' | 'right' | 'clear';
  dots: boolean;
}

/** El aspecto de un párrafo. */
export interface ParaLook {
  align?: string;
  before?: number;
  after?: number;
  line?: number;
  rule?: string;
  left?: number;
  right?: number;
  first?: number;
  list?: string;
  level?: number;
  newPage?: boolean;
  keepNext?: boolean;
  keepLines?: boolean;
  snug?: boolean;
  rtl?: boolean;
  back?: string;
  tabs?: Tab[];
  borders?: Partial<Record<Side, Border | null>>;
}

const HIGHLIGHT: Record<string, string> = {
  yellow: 'FFFF00', green: '00FF00', cyan: '00FFFF', magenta: 'FF00FF', blue: '0000FF', red: 'FF0000',
  darkBlue: '00008B', darkCyan: '008B8B', darkGreen: '006400', darkMagenta: '800080', darkRed: '8B0000',
  darkYellow: '808000', darkGray: 'A9A9A9', lightGray: 'D3D3D3', black: '000000', white: 'FFFFFF',
};

/** Un color «RRGGBB»; «auto» y lo que no se entienda, nada. */
const color = (value: string | undefined) =>
  value && /^[0-9a-f]{6}$/i.test(value) ? value.toUpperCase() : undefined;

export function shade(el: Element | undefined): string | undefined {
  const shd = kid(el, 'shd');
  if (attr(shd, 'val') === 'solid') return color(attr(shd, 'color')) ?? color(attr(shd, 'fill'));
  return color(attr(shd, 'fill'));
}

/** Quita lo que no se dijo, para que al juntar estilos no pise lo heredado. */
function said<T extends object>(look: T): T {
  for (const key of Object.keys(look) as (keyof T)[]) if (look[key] === undefined) delete look[key];
  return look;
}

export function borders(el: Element | undefined): Partial<Record<string, Border | null>> {
  const out: Partial<Record<string, Border | null>> = {};
  for (const side of el?.children ?? []) {
    const name = { start: 'left', end: 'right' }[side.localName] ?? side.localName;
    const kind = attr(side, 'val');
    out[name] =
      !kind || kind === 'nil' || kind === 'none'
        ? null
        : {
            width: Math.max(0.25, Math.min(6, (parseFloat(attr(side, 'sz') ?? '4') || 4) / 8)),
            color: color(attr(side, 'color')) ?? '000000',
          };
  }
  return out;
}

// ── Documento ───────────────────────────────────────────────────────────

interface Level {
  format: string;
  text: string;
  start: number;
  para: ParaLook;
  run: RunLook;
}

/** Las condiciones de un estilo de tabla: la primera fila, las alternas… */
export interface TableStyle {
  table: Element[];
  parts: Map<string, Element[]>;
  para: ParaLook;
  run: RunLook;
}

interface Relation {
  target: string;
  outside: boolean;
}

/** Una parte del documento con sus relaciones: el cuerpo, un encabezado… */
export interface Part {
  root: Element;
  relations: Map<string, Relation>;
}

const MAX_XML = 20 * 1024 * 1024;

export class Word {
  body!: Part;
  base: { run: RunLook; para: ParaLook } = { run: {}, para: {} };
  defaultStyle = '';
  tabEvery = 36;
  /** Word 2010 y anteriores sacan las tablas un poco al margen. */
  old = false;
  evenPages = false;
  lang = '';
  #zip!: Zip;
  #theme = { major: '', minor: '' };
  #colors = new Map<string, string>();
  #styles = new Map<string, Element>();
  #chains = new Map<string, { run: RunLook; para: ParaLook; list: boolean }>();
  #lists = new Map<string, Level[]>();
  #notes = new Map<string, Map<string, Part>>();

  static async open(file: Blob): Promise<Word> {
    const word = new Word();
    const zip = (word.#zip = await Zip.open(file));
    // Dónde está el documento lo dice la raíz; casi siempre, en su sitio de siempre.
    let main = 'word/document.xml';
    if (!zip.entries.has(main)) {
      const root = await word.#relations('');
      main = [...root.values()].find((r) => /document\d*\.xml$/.test(r.target))?.target ?? main;
    }
    word.body = await word.part(main);
    const at = (kind: string) =>
      [...word.body.relations.values()].find((r) => !r.outside && r.target.endsWith(`/${kind}.xml`))?.target;
    const read = async (kind: string) => {
      const name = at(kind) ?? `word/${kind}.xml`;
      return zip.entries.has(name) ? word.#xml(name) : undefined;
    };
    const theme = [...zip.entries.keys()].find((n) => /^word\/theme\/theme\d*\.xml$/.test(n));
    if (theme) word.#readTheme(await word.#xml(theme));
    word.#readStyles(await read('styles'));
    word.#readLists(await read('numbering'));
    word.#readSettings(await read('settings'));
    for (const kind of ['footnotes', 'endnotes']) {
      const name = at(kind);
      if (!name || !zip.entries.has(name)) continue;
      const part = await word.part(name);
      const notes = new Map<string, Part>();
      for (const note of part.root.children) {
        const type = attr(note, 'type');
        if (!type || type === 'normal') notes.set(attr(note, 'id') ?? '', { ...part, root: note });
      }
      word.#notes.set(kind, notes);
    }
    return word;
  }

  async #xml(name: string): Promise<Element> {
    const bytes = await this.#zip.read(name);
    if (bytes.length > MAX_XML) throw new ConvertError(t('Lo que lleva dentro es demasiado grande.'));
    return parse(bytes);
  }

  async #relations(name: string): Promise<Map<string, Relation>> {
    const cut = name.lastIndexOf('/') + 1;
    const folder = name.slice(0, cut);
    const file = `${folder}_rels/${name.slice(cut)}.rels`;
    const out = new Map<string, Relation>();
    if (!this.#zip.entries.has(file)) return out;
    for (const rel of (await this.#xml(file)).children) {
      const outside = rel.getAttribute('TargetMode') === 'External';
      let target = rel.getAttribute('Target') ?? '';
      if (!outside) {
        const steps: string[] = [];
        for (const step of (target.startsWith('/') ? target : folder + target).split('/')) {
          if (step === '..') steps.pop();
          else if (step && step !== '.') steps.push(step);
        }
        target = steps.join('/');
      }
      out.set(rel.getAttribute('Id') ?? '', { target, outside });
    }
    return out;
  }

  async part(name: string): Promise<Part> {
    return { root: await this.#xml(name), relations: await this.#relations(name) };
  }

  /** Un archivo de dentro, por ejemplo una imagen. `null` si no está. */
  async file(name: string): Promise<Uint8Array<ArrayBuffer> | null> {
    return this.#zip.entries.has(name) ? this.#zip.read(name) : null;
  }

  note(kind: 'footnotes' | 'endnotes', id: string): Part | undefined {
    return this.#notes.get(kind)?.get(id);
  }

  #readTheme(theme: Element) {
    const font = (name: string) => deep(deep(theme, name), 'latin')?.getAttribute('typeface') ?? '';
    this.#theme = { major: font('majorFont'), minor: font('minorFont') };
    for (const entry of deep(theme, 'clrScheme')?.children ?? []) {
      const c = entry.children[0];
      const found = color(c?.getAttribute('lastClr') ?? c?.getAttribute('val') ?? undefined);
      if (found) this.#colors.set(entry.localName, found);
    }
  }

  #readStyles(root: Element | undefined) {
    const defaults = kid(root, 'docDefaults');
    this.base = {
      run: this.run(kid(kid(defaults, 'rPrDefault'), 'rPr')),
      para: this.para(kid(kid(defaults, 'pPrDefault'), 'pPr')),
    };
    this.lang = attr(kid(kid(kid(defaults, 'rPrDefault'), 'rPr'), 'lang'), 'val') ?? '';
    for (const style of kids(root, 'style')) {
      const id = attr(style, 'styleId');
      if (!id) continue;
      this.#styles.set(id, style);
      if (attr(style, 'type') === 'paragraph' && ['1', 'true'].includes(attr(style, 'default') ?? '')) {
        this.defaultStyle = id;
      }
    }
  }

  #readLists(root: Element | undefined) {
    const shapes = new Map(kids(root, 'abstractNum').map((el) => [attr(el, 'abstractNumId'), el]));
    const level = (el: Element): Level => ({
      format: val(el, 'numFmt') ?? 'decimal',
      text: val(el, 'lvlText') ?? '',
      start: whole(val(el, 'start')) ?? 1,
      para: this.para(kid(el, 'pPr')),
      run: this.run(kid(el, 'rPr')),
    });
    for (const num of kids(root, 'num')) {
      const levels: Level[] = [];
      const add = (el: Element) => (levels[Math.min(8, Math.max(0, whole(attr(el, 'ilvl')) ?? 0))] = level(el));
      kids(shapes.get(val(num, 'abstractNumId')), 'lvl').forEach(add);
      for (const change of kids(num, 'lvlOverride')) {
        const own = kid(change, 'lvl');
        if (own) add(own);
        const start = whole(val(change, 'startOverride'));
        const at = levels[whole(attr(change, 'ilvl')) ?? 0];
        if (at && start !== undefined) at.start = start;
      }
      this.#lists.set(attr(num, 'numId') ?? '', levels);
    }
  }

  #readSettings(root: Element | undefined) {
    this.tabEvery = Math.max(6, points(val(root, 'defaultTabStop')) ?? 36);
    this.evenPages = on(root, 'evenAndOddHeaders') ?? false;
    const mode = kids(kid(root, 'compat'), 'compatSetting').find((el) => attr(el, 'name') === 'compatibilityMode');
    this.old = (whole(attr(mode, 'val')) ?? 12) < 15;
  }

  list(id: string | undefined): Level[] | undefined {
    return id && id !== '0' ? this.#lists.get(id) : undefined;
  }

  /** Lee el aspecto de un texto (`rPr`). */
  run(el: Element | undefined): RunLook {
    if (!el) return {};
    const fonts = kid(el, 'rFonts');
    const theme = attr(fonts, 'asciiTheme');
    const tint = kid(el, 'color');
    const size = points(val(el, 'sz'), 2);
    const highlight = val(el, 'highlight');
    const raise = val(el, 'vertAlign');
    return said({
      bold: on(el, 'b'),
      italic: on(el, 'i'),
      underline: on(el, 'u'),
      strike: on(el, 'strike') ?? on(el, 'dstrike'),
      caps: on(el, 'caps'),
      small: on(el, 'smallCaps'),
      hidden: on(el, 'vanish'),
      size: size === undefined ? undefined : Math.max(1, Math.min(400, size)),
      color: tint
        ? (color(attr(tint, 'val')) ?? this.#colors.get(attr(tint, 'themeColor') ?? '') ?? '000000')
        : undefined,
      back: (highlight ? HIGHLIGHT[highlight] : undefined) ?? shade(el),
      font: (theme ? (theme.startsWith('major') ? this.#theme.major : this.#theme.minor) : '') || attr(fonts, 'ascii'),
      raise: raise === 'superscript' || raise === 'subscript' || raise === 'baseline' ? raise : undefined,
      spacing: points(val(el, 'spacing')),
    });
  }

  /** Lee el aspecto de un párrafo (`pPr`). */
  para(el: Element | undefined): ParaLook {
    if (!el) return {};
    const space = kid(el, 'spacing');
    const indent = kid(el, 'ind');
    const list = kid(el, 'numPr');
    const hanging = points(attr(indent, 'hanging'));
    const line = attr(space, 'line');
    const frame = kid(el, 'pBdr');
    const stops = kid(el, 'tabs');
    return said({
      align: val(el, 'jc'),
      before: points(attr(space, 'before')),
      after: points(attr(space, 'after')),
      // En veinteavos de punto, o en partes de 240 si es «auto».
      line: line === undefined ? undefined : points(line, 1),
      rule: attr(space, 'lineRule') ?? (line === undefined ? undefined : 'auto'),
      left: points(attr(indent, 'left') ?? attr(indent, 'start')),
      right: points(attr(indent, 'right') ?? attr(indent, 'end')),
      first: hanging === undefined ? points(attr(indent, 'firstLine')) : -hanging,
      list: val(list, 'numId'),
      level: list ? Math.min(8, Math.max(0, whole(val(list, 'ilvl')) ?? 0)) : undefined,
      newPage: on(el, 'pageBreakBefore'),
      keepNext: on(el, 'keepNext'),
      keepLines: on(el, 'keepLines'),
      snug: on(el, 'contextualSpacing'),
      rtl: on(el, 'bidi'),
      back: shade(el),
      borders: frame ? (borders(frame) as ParaLook['borders']) : undefined,
      tabs: stops
        ? kids(stops, 'tab').map((tab) => {
            const kind = attr(tab, 'val') ?? 'left';
            return {
              at: points(attr(tab, 'pos')) ?? 0,
              kind: kind === 'clear' || kind === 'center' ? kind : /right|end|decimal/.test(kind) ? 'right' : 'left',
              dots: attr(tab, 'leader') === 'dot',
            };
          })
        : undefined,
    });
  }

  /** Un estilo con todo lo que hereda. */
  style(id: string | undefined): { run: RunLook; para: ParaLook; list: boolean } {
    const known = this.#chains.get(id ?? '');
    if (known) return known;
    const out = { run: {}, para: {}, list: false };
    for (const style of this.#line(id)) {
      const para = this.para(kid(style, 'pPr'));
      // Si el estilo trae lista, la sangría la pone ella salvo que la diga él.
      if (para.list) out.list = para.left === undefined;
      Object.assign(out.run, this.run(kid(style, 'rPr')));
      Object.assign(out.para, para);
    }
    this.#chains.set(id ?? '', out);
    return out;
  }

  /** El estilo y sus antepasados, el más antiguo primero. */
  #line(id: string | undefined): Element[] {
    const line: Element[] = [];
    for (let at = id; at && line.length < 20; ) {
      const style = this.#styles.get(at);
      if (!style || line.includes(style)) break;
      line.unshift(style);
      at = val(style, 'basedOn');
    }
    return line;
  }

  table(id: string | undefined): TableStyle {
    const out: TableStyle = { table: [], parts: new Map(), para: {}, run: {} };
    for (const style of this.#line(id)) {
      const look = kid(style, 'tblPr');
      if (look) out.table.push(look);
      Object.assign(out.para, this.para(kid(style, 'pPr')));
      Object.assign(out.run, this.run(kid(style, 'rPr')));
      for (const part of kids(style, 'tblStylePr')) {
        const type = attr(part, 'type') ?? '';
        out.parts.set(type, [...(out.parts.get(type) ?? []), part]);
      }
    }
    return out;
  }
}
