// El formato de los artículos de la wiki: un Markdown pequeño que se
// convierte en piezas, nunca en HTML, así que nada de lo que alguien escriba
// puede colarse como código en la página. `blocks` lo lee y `source` lo
// vuelve a escribir: el editor trabaja con las piezas y guarda el texto.
import { pieces } from './links';

/** Un trozo de texto con el formato que lleva encima. */
export interface Span {
  text: string;
  strong?: boolean;
  em?: boolean;
  under?: boolean;
  strike?: boolean;
  mark?: boolean;
  code?: boolean;
  /** Enlace a una dirección de internet. */
  url?: string;
  /** Enlace a otro artículo de la misma wiki, por su título. */
  wiki?: string;
  /** Color del texto, como `#f07178`. */
  color?: string;
  /** Color con el que se resalta; `mark` sin color es el amarillo de siempre. */
  bg?: string;
  /** Tamaño de la letra, en píxeles. */
  size?: number;
  /** Tipo de letra: una de `FONTS`. */
  font?: string;
  /** Subíndice o superíndice. */
  pos?: 'sub' | 'sup';
  /** Una nota al pie: el trozo no lleva texto, solo la nota. */
  note?: string;
}

export type Align = 'center' | 'right' | 'justify';

/** Un párrafo: su texto y cómo se coloca. */
export interface Para {
  spans: Span[];
  /** Sin decir nada, a la izquierda. */
  align?: Align;
  /** Interlineado, como `1.5`. */
  lh?: number;
}

/** Una celda de una tabla, que puede ocupar varias columnas o filas. */
export interface Cell extends Para {
  colspan: number;
  rowspan: number;
}

/** Los tipos de letra que se pueden elegir, con las fuentes que los pintan. */
export const FONTS: Record<string, string> = {
  serif: "Georgia, 'Times New Roman', 'Noto Serif', 'DejaVu Serif', serif",
  mono: "ui-monospace, 'JetBrains Mono', 'Cascadia Code', Menlo, Consolas, monospace",
  narrow: "'Arial Narrow', 'Roboto Condensed', 'Liberation Sans Narrow', sans-serif",
  hand: "'Segoe Print', 'Comic Sans MS', 'Comic Neue', 'Chalkboard SE', cursive",
};
export const SIZES = [10, 12, 14, 16, 18, 20, 24, 28, 36, 48];
export const LINE_HEIGHTS = [1, 1.15, 1.5, 2, 2.5];

export interface Item {
  spans: Span[];
  /** Solo en las listas de casillas. */
  checked: boolean;
  /** Listas que cuelgan de este elemento, con más sangría. */
  lists: List[];
}

export interface List {
  kind: 'list';
  style: 'bullet' | 'ordered' | 'task';
  items: Item[];
}

export type Block =
  | ({ kind: 'heading'; level: 1 | 2 | 3 } & Para)
  | ({ kind: 'para' } & Para)
  | List
  | { kind: 'quote'; paras: Para[] }
  | { kind: 'code'; text: string }
  | { kind: 'rule' }
  /** El índice del artículo: se arma solo con sus títulos. */
  | { kind: 'toc' }
  /** La primera fila hace de cabecera. */
  | { kind: 'table'; rows: Cell[][] };

type Flag = 'strong' | 'em' | 'under' | 'strike' | 'mark';
const FLAGS: Flag[] = ['strong', 'em', 'under', 'strike', 'mark'];
const SIGN: Record<Flag, string> = { strong: '**', em: '*', under: '__', strike: '~~', mark: '==' };
const BY_SIGN: Record<string, Flag[]> = {
  '*': ['em'],
  '**': ['strong'],
  '***': ['strong', 'em'],
  __: ['under'],
  '~~': ['strike'],
  '==': ['mark'],
};

/** Color, tamaño y demás, que van en marcas como `{c=#f07178 s=18}…{/}`. */
type Style = Pick<Span, 'color' | 'bg' | 'size' | 'font' | 'pos'>;
const STYLE_KEYS = ['color', 'bg', 'size', 'font', 'pos'] as const;
const HEX = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i;

function readStyle(text: string): Style {
  const style: Style = {};
  for (const word of text.split(' ')) {
    const value = word.slice(2);
    if (word[0] === 'c' && HEX.test(value)) style.color = value.toLowerCase();
    else if (word[0] === 'b' && HEX.test(value)) style.bg = value.toLowerCase();
    else if (word[0] === 's' && /^\d{1,2}$/.test(value) && +value >= 8 && +value <= 72) {
      style.size = +value;
    } else if (word[0] === 'f' && value in FONTS) style.font = value;
    else if (word[0] === 'v' && (value === 'sub' || value === 'sup')) style.pos = value;
  }
  return style;
}

function writeStyle(style: Style): string {
  const words = [
    style.color && `c=${style.color}`,
    style.bg && `b=${style.bg}`,
    style.size && `s=${style.size}`,
    style.font && `f=${style.font}`,
    style.pos && `v=${style.pos}`,
  ].filter(Boolean);
  return words.length > 0 ? `{${words.join(' ')}}` : '{/}';
}

const sameStyle = (a: Style, b: Style) => STYLE_KEYS.every((key) => a[key] === b[key]);

/**
 * Lo que un párrafo dice de sí mismo al empezar, como `{:center 1.5}`: cómo
 * se alinea, su interlineado y, en una tabla, cuántas celdas ocupa.
 */
interface Lead {
  align?: Align;
  lh?: number;
  colspan?: number;
  rowspan?: number;
  /** Celda tapada por otra que ocupa varias. */
  covered?: boolean;
  toc?: boolean;
}

function lead(text: string): [Lead, string] {
  const m = /^\s*\{:([^{}\n]*)\}[ \t]*/.exec(text);
  if (!m) return [{}, text];
  const out: Lead = {};
  for (const word of m[1].trim().split(/\s+/)) {
    if (word === 'center' || word === 'right' || word === 'justify') out.align = word;
    else if (word === '-') out.covered = true;
    else if (word === 'toc') out.toc = true;
    else if (/^[cr]\d{1,2}$/.test(word)) {
      const n = Math.max(1, +word.slice(1));
      if (word[0] === 'c') out.colspan = n;
      else out.rowspan = n;
    } else if (/^\d(\.\d{1,2})?$/.test(word) && +word >= 1 && +word <= 3) out.lh = +word;
  }
  return [out, text.slice(m[0].length)];
}

function writeLead(para: Partial<Cell>): string {
  const words = [
    (para.colspan ?? 1) > 1 && `c${para.colspan}`,
    (para.rowspan ?? 1) > 1 && `r${para.rowspan}`,
    para.align,
    para.lh && String(para.lh),
  ].filter(Boolean);
  return words.length > 0 ? `{:${words.join(' ')}} ` : '';
}

/** Un párrafo a partir de su texto, con lo que diga al empezar. */
function para(text: string): Para & Lead {
  const [head, rest] = lead(text);
  const out: Para & Lead = { ...head, spans: inline(rest) };
  return out;
}

const placed = ({ spans, align, lh }: Para): Para => ({
  spans,
  ...(align ? { align } : {}),
  ...(lh ? { lh } : {}),
});

// ── Leer ────────────────────────────────────────────────────────────────

/** Una pieza de la línea ya troceada: texto, o una marca que abre o cierra. */
interface Token {
  text: string;
  url?: string;
  wiki?: string;
  code?: boolean;
  /** Borde de un enlace: no pinta nada, pero cuenta como letra vecina. */
  edge?: boolean;
  /** Cambia el color, tamaño y demás de lo que viene detrás. */
  style?: Style;
  note?: string;
  /** Qué formatos enciende o apaga, si es una marca. */
  flags?: Flag[];
  /** Los de `flags` que resultaron no tener pareja: se quedan como texto. */
  dead?: Flag[];
}

const ATOM =
  /\\[\\*_~=`[\]|#>\-.)•{}^]|`([^`\n]+)`|\[\[([^[\]\n|]+)(?:\|([^[\]\n]+))?\]\]|\[((?:\\.|[^[\]\n\\])+)\]\((https?:\/\/[^\s()]+)\)|\{(\/|[cbsfv]=[^\s{}]+(?: [cbsfv]=[^\s{}]+)*)\}|\^\[((?:\\.|[^\]\n\\])+)\]/g;
const SIGNS = /\\([\\*_~=`[\]|#>\-.)•{}^])|\*{1,3}|__|~~|==/g;

/** Trocea texto corriente en letras y marcas de formato. */
function lex(text: string, out: Token[], url?: string) {
  let at = 0;
  const plain = (chunk: string) => {
    if (chunk) out.push({ text: chunk, url });
  };
  for (const m of text.matchAll(SIGNS)) {
    plain(text.slice(at, m.index));
    at = m.index + m[0].length;
    if (m[1] !== undefined) plain(m[1]);
    else out.push({ text: m[0], url, flags: BY_SIGN[m[0]] });
  }
  plain(text.slice(at));
}

const isSpace = (c: string | undefined) => c === undefined || /\s/.test(c);

/** Parte una línea en trozos de texto con su formato. */
export function inline(text: string): Span[] {
  const tokens: Token[] = [];
  const loose = (chunk: string) => {
    for (const piece of pieces(chunk)) {
      if (piece.url) tokens.push({ text: piece.text, url: piece.url });
      else lex(piece.text, tokens);
    }
  };
  let at = 0;
  for (const m of text.matchAll(ATOM)) {
    // Lo que va tras una barra invertida es texto: lo resuelve `lex`.
    if (m[0][0] === '\\') continue;
    if (m.index > at) loose(text.slice(at, m.index));
    at = m.index + m[0].length;
    if (m[1] !== undefined) tokens.push({ text: m[1], code: true });
    else if (m[2] !== undefined) {
      const title = m[2].trim();
      tokens.push({ text: (m[3] ?? title).trim(), wiki: title });
    } else if (m[4] !== undefined) {
      tokens.push({ text: '', edge: true });
      lex(m[4], tokens, m[5]);
      tokens.push({ text: '', edge: true });
    } else if (m[6] !== undefined) {
      tokens.push({ text: '', edge: true, style: m[6] === '/' ? {} : readStyle(m[6]) });
    } else {
      tokens.push({ text: '', edge: true, note: m[7].replace(/\\(.)/g, '$1').trim() });
    }
  }
  if (at < text.length) loose(text.slice(at));

  // Una marca abre si tiene una letra detrás y cierra si la tiene delante;
  // las que se quedan sin pareja son texto, como un asterisco suelto.
  const open: Partial<Record<Flag, Token>> = {};
  tokens.forEach((token, i) => {
    if (!token.flags) return;
    const before = tokens[i - 1];
    const after = tokens[i + 1];
    const canClose = before !== undefined && (before.edge || !isSpace(before.text.at(-1)));
    const canOpen = after !== undefined && (after.edge || !isSpace(after.text[0]));
    token.dead = [];
    for (const flag of token.flags) {
      if (open[flag]) {
        if (canClose) delete open[flag];
        else token.dead.push(flag);
      } else if (canOpen) open[flag] = token;
      else token.dead.push(flag);
    }
  });
  for (const flag of FLAGS) open[flag]?.dead!.push(flag);

  const out: Span[] = [];
  const on = new Set<Flag>();
  let style: Style = {};
  const push = (span: Span) => {
    if (span.text === '') return;
    for (const flag of on) span[flag] = true;
    if (!span.code) Object.assign(span, style);
    const last = out.at(-1);
    if (last && same(last, span)) last.text += span.text;
    else out.push(span);
  };
  for (const token of tokens) {
    if (token.style) style = token.style;
    if (token.note) out.push({ text: '', note: token.note });
    if (token.edge) continue;
    if (!token.flags) {
      const span: Span = { text: token.text };
      if (token.url) span.url = token.url;
      if (token.wiki) span.wiki = token.wiki;
      if (token.code) span.code = true;
      push(span);
      continue;
    }
    for (const flag of token.flags) {
      if (token.dead!.includes(flag)) {
        const span: Span = { text: SIGN[flag] };
        if (token.url) span.url = token.url;
        push(span);
      } else if (on.has(flag)) on.delete(flag);
      else on.add(flag);
    }
  }
  return out;
}

/** Si dos trozos llevan el mismo formato y pueden ir juntos. */
export function same(a: Span, b: Span): boolean {
  return (
    a.note === undefined &&
    b.note === undefined &&
    FLAGS.every((flag) => !!a[flag] === !!b[flag]) &&
    !!a.code === !!b.code &&
    a.url === b.url &&
    a.wiki === b.wiki &&
    sameStyle(a, b)
  );
}

const ITEM = /^(\s*)(?:[-*•]|(\d{1,3})[.)])\s+(.*)$/;
const TASK = /^\[([ xX])\](?:\s+(.*))?$/;
const HEADING = /^(#{1,3})\s+(.*?)\s*#*$/;
const QUOTE = /^\s*>\s?/;
const TABLE_RULE = /^\s*\|\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$/;

/** Las celdas de una fila de tabla: `| a | b |`. */
function cells(line: string): string[] {
  const out: string[] = [];
  let cell = '';
  const text = line.trim().replace(/^\|/, '');
  for (let i = 0; i < text.length; i++) {
    if (text[i] === '\\' && i + 1 < text.length) {
      // Una barra dentro de la celda viene como `\|`; lo demás sigue igual.
      cell += text[i + 1] === '|' ? '|' : text[i] + text[i + 1];
      i++;
    } else if (text[i] === '|') {
      out.push(cell.trim());
      cell = '';
    } else cell += text[i];
  }
  if (cell.trim() !== '') out.push(cell.trim());
  return out;
}

/** Arma las listas de unas líneas seguidas, colgando las que traen más sangría. */
function lists(lines: string[]): List[] {
  const out: List[] = [];
  const stack: { indent: number; list: List; parent: Item | null }[] = [];
  for (const line of lines) {
    const m = ITEM.exec(line)!;
    const indent = m[1].replace(/\t/g, '    ').length;
    const task = m[2] === undefined ? TASK.exec(m[3]) : null;
    const style: List['style'] = m[2] !== undefined ? 'ordered' : task ? 'task' : 'bullet';
    const item: Item = {
      spans: inline(task ? (task[2] ?? '') : m[3]),
      checked: !!task && task[1] !== ' ',
      lists: [],
    };
    while (stack.length > 0 && stack.at(-1)!.indent > indent) stack.pop();
    let top = stack.at(-1);
    if (!top || indent > top.indent || top.list.style !== style) {
      const list: List = { kind: 'list', style, items: [] };
      // Con más sangría cuelga del último elemento; si solo cambia el tipo,
      // es otra lista al lado de la anterior.
      const nested = top !== undefined && indent > top.indent;
      const parent = !top ? null : nested ? top.list.items.at(-1)! : top.parent;
      if (parent) parent.lists.push(list);
      else out.push(list);
      if (top && !nested) stack.pop();
      top = { indent: top && !nested ? top.indent : indent, list, parent };
      stack.push(top);
    }
    top.list.items.push(item);
  }
  return out;
}

/** Convierte el texto de un artículo en bloques: títulos, párrafos, listas… */
export function blocks(source: string): Block[] {
  const out: Block[] = [];
  const lines = source.replace(/\r\n?/g, '\n').split('\n');
  let lines_: string[] = [];
  const flush = () => {
    if (lines_.length > 0) {
      const read = para(lines_.join('\n'));
      if (read.toc && read.spans.length === 0) out.push({ kind: 'toc' });
      else out.push({ kind: 'para', ...placed(read) });
    }
    lines_ = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (line.trim() === '') {
      flush();
      continue;
    }
    if (/^\s*```/.test(line)) {
      flush();
      const code: string[] = [];
      for (i++; i < lines.length && !/^\s*```/.test(lines[i]); i++) code.push(lines[i]);
      out.push({ kind: 'code', text: code.join('\n') });
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      flush();
      out.push({
        kind: 'heading',
        level: heading[1].length as 1 | 2 | 3,
        ...placed(para(heading[2])),
      });
      continue;
    }
    if (/^\s*(-{3,}|\*{3,})\s*$/.test(line)) {
      flush();
      out.push({ kind: 'rule' });
      continue;
    }
    if (/^\s*\|/.test(line) && TABLE_RULE.test(lines[i + 1] ?? '')) {
      flush();
      const head = cells(line);
      const rows = [head];
      for (i += 2; i < lines.length && /^\s*\|/.test(lines[i]); i++) rows.push(cells(lines[i]));
      i--;
      const width = Math.max(1, head.length);
      out.push({
        kind: 'table',
        rows: rows.map((row) =>
          Array.from({ length: width }, (_, column) => para(row[column] ?? ''))
            // Las tapadas por una celda que ocupa varias no existen.
            .filter((cell) => !cell.covered)
            .map((cell) => ({
              ...placed(cell),
              colspan: cell.colspan ?? 1,
              rowspan: cell.rowspan ?? 1,
            })),
        ),
      });
      continue;
    }
    if (ITEM.test(line)) {
      flush();
      const run: string[] = [];
      for (; i < lines.length && ITEM.test(lines[i]); i++) run.push(lines[i]);
      i--;
      out.push(...lists(run));
      continue;
    }
    if (QUOTE.test(line)) {
      flush();
      const paras: string[][] = [[]];
      for (; i < lines.length && QUOTE.test(lines[i]); i++) {
        const text = lines[i].replace(QUOTE, '');
        if (text.trim() === '') paras.push([]);
        else paras.at(-1)!.push(text);
      }
      i--;
      out.push({
        kind: 'quote',
        paras: paras.filter((p) => p.length > 0).map((p) => placed(para(p.join('\n')))),
      });
      continue;
    }
    lines_.push(line.trim());
  }
  flush();
  return out;
}

// ── Escribir ────────────────────────────────────────────────────────────

/** Protege lo que, escrito tal cual, se leería como una marca de formato. */
function escape(text: string, inLink: boolean): string {
  let out = '';
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    const next = text[i + 1];
    if (c === '\\') out += next === undefined || '\\*_~=`[]|#>-.)•{}^'.includes(next) ? '\\\\' : c;
    else if (c === '`' || c === '{') out += `\\${c}`;
    else if (c === '[' || c === ']') {
      const hit =
        inLink ||
        (c === '[' && (next === '[' || text[i - 1] === '^')) ||
        (c === ']' && next === '(');
      out += hit ? `\\${c}` : c;
    } else if (c === '*' || ((c === '_' || c === '~' || c === '=') && next === c)) {
      let end = i;
      while (text[end + 1] === c) end++;
      // Sueltas entre espacios no hacen nada: se dejan como están.
      const lone = i > 0 && end < text.length - 1 && isSpace(text[i - 1]) && isSpace(text[end + 1]);
      out += (lone ? c : `\\${c}`).repeat(end - i + 1);
      i = end;
    } else out += c;
  }
  return out;
}

/** Si una dirección se sigue reconociendo igual con lo que lleva pegado detrás. */
function follows(link: Span, after: Span): boolean {
  if (after.code || after.wiki !== undefined || after.url !== undefined) return false;
  if (FLAGS.some((flag) => after[flag])) return false;
  const glued = /^\S*/.exec(after.text)![0];
  if (escape(glued, false) !== glued) return false;
  const first = pieces(link.text + glued)[0];
  return first.url === link.url && first.text === link.text;
}

/** Escribe unos trozos de texto con sus marcas. */
function line(spans: Span[], oneLine = false): string {
  // Cada trozo se parte en espacios del principio, texto y espacios del
  // final: una marca no puede abrirse ni cerrarse pegada a un espacio.
  const parts: (Span & { blank: boolean })[] = [];
  for (const span of spans) {
    if (span.note !== undefined) {
      parts.push({ text: '', note: span.note, blank: false });
      continue;
    }
    const text = oneLine ? span.text.replace(/\s*\n\s*/g, ' ') : span.text;
    if (span.code || span.wiki) {
      const clean = text.replace(/\n/g, ' ');
      if (clean !== '') {
        parts.push(
          span.code
            ? { text: clean.replace(/`/g, "'"), code: true, url: undefined, blank: false }
            : { ...span, text: clean, code: false, url: undefined, blank: false },
        );
      }
      continue;
    }
    const m = /^(\s*)([\s\S]*?)(\s*)$/.exec(text)!;
    if (m[1]) parts.push({ ...span, text: m[1], blank: true });
    if (m[2]) parts.push({ ...span, text: m[2], blank: false });
    if (m[3]) parts.push({ ...span, text: m[3], blank: true });
  }
  for (const flag of FLAGS) {
    for (let i = 0; i < parts.length; i++) {
      if (!parts[i][flag]) continue;
      let end = i;
      while (parts[end + 1]?.[flag]) end++;
      for (let j = i; j <= end && parts[j].blank; j++) parts[j][flag] = false;
      for (let j = end; j >= i && parts[j].blank; j--) parts[j][flag] = false;
      i = end;
    }
  }

  let out = '';
  const on = new Set<Flag>();
  let style: Style = {};
  const restyle = (want: Style) => {
    const next: Style = {};
    for (const key of STYLE_KEYS) if (want[key]) (next as Record<string, unknown>)[key] = want[key];
    if (sameStyle(style, next)) return false;
    style = next;
    out += writeStyle(next);
    return true;
  };
  const toggle = (want: Partial<Span>) => {
    const changed = FLAGS.filter((flag) => !!want[flag] !== on.has(flag));
    for (const flag of changed) {
      if (on.has(flag)) on.delete(flag);
      else on.add(flag);
    }
    const stars = changed.filter((flag) => flag === 'strong' || flag === 'em');
    const rest = changed.filter((flag) => flag !== 'strong' && flag !== 'em');
    out += stars.map((flag) => SIGN[flag]).join('') + rest.map((flag) => SIGN[flag]).join('');
    return changed.length > 0;
  };
  parts.forEach((part, i) => {
    const before = parts[i - 1];
    const after = parts[i + 1];
    if (part.note !== undefined) {
      const text = part.note.replace(/\s+/g, ' ').replace(/[\\\]]/g, '\\$&').trim();
      if (text !== '') out += `^[${text}]`;
      return;
    }
    if (part.code) {
      toggle({});
      restyle({});
      out += `\`${part.text}\``;
      return;
    }
    const startsLink = part.url !== undefined && (before?.code || before?.url !== part.url);
    const endsLink = part.url !== undefined && (after?.code || after?.url !== part.url);
    const calm = isSpace(out.at(-1));
    const toggled = [toggle(part), restyle(part)].some(Boolean);
    if (part.wiki !== undefined) {
      const title = part.wiki.replace(/[[\]|\n]/g, ' ').trim();
      const text = part.text.replace(/[[\]\n]/g, ' ');
      out += text.trim() === title ? `[[${title}]]` : `[[${title}|${text}]]`;
      return;
    }
    if (part.url === undefined) {
      out += escape(part.text, false);
      return;
    }
    // Una dirección que ya se reconoce sola va tal cual, sin corchetes.
    const found = pieces(part.text);
    const bare =
      startsLink &&
      endsLink &&
      calm &&
      !toggled &&
      on.size === 0 &&
      sameStyle(style, {}) &&
      found.length === 1 &&
      found[0].url === part.url &&
      (after === undefined || after.blank || follows(part, after));
    if (bare) {
      out += part.text;
      return;
    }
    if (startsLink) out += '[';
    out += escape(part.text, true);
    if (endsLink) out += `](${part.url.replace(/[\s()]/g, (c) => encodeURIComponent(c))})`;
  });
  toggle({});
  restyle({});
  return out;
}

/** Protege el comienzo de una línea de párrafo que parecería otra cosa. */
function guard(text: string): string {
  if (/^(#{1,3}\s|[>|]|[-*•]\s|-{3,}\s*$|\*{3,}\s*$)/.test(text)) return `\\${text}`;
  return text.replace(/^(\d{1,3})([.)]\s)/, '$1\\$2');
}

function paragraph(target: Para, protect = true): string {
  const text = line(target.spans)
    .split('\n')
    .map((row) => (protect ? guard(row.trim()) : row.trim()))
    .filter((row) => row !== '')
    .join('\n');
  return text === '' ? '' : writeLead(target) + text;
}

/**
 * Una tabla como filas de celdas escritas, todas igual de largas: donde una
 * celda ocupa varias, las que tapa se escriben como `{:-}`.
 */
function grid(rows: Cell[][]): string[][] {
  const out: string[][] = rows.map(() => []);
  rows.forEach((row, r) => {
    let c = 0;
    for (const cell of row) {
      while (out[r][c] !== undefined) c++;
      const text = line(cell.spans, true).trim().replace(/\|/g, '\\|');
      const rowspan = Math.min(cell.rowspan, rows.length - r);
      for (let y = 0; y < rowspan; y++) {
        for (let x = 0; x < cell.colspan; x++) out[r + y][c + x] = '{:-}';
      }
      out[r][c] = (writeLead({ ...cell, rowspan }) + text).trim();
      c += cell.colspan;
    }
  });
  const width = Math.max(1, ...out.map((row) => row.length));
  return out.map((row) => Array.from({ length: width }, (_, c) => row[c] ?? ''));
}

function list(target: List, depth: number, out: string[]) {
  target.items.forEach((item, i) => {
    const sign =
      target.style === 'ordered' ? `${i + 1}.` : target.style === 'task' ? `- [${item.checked ? 'x' : ' '}]` : '-';
    out.push(`${'  '.repeat(depth)}${sign} ${line(item.spans, true).trim()}`);
    for (const inner of item.lists) list(inner, depth + 1, out);
  });
}

/** Escribe unos bloques como el texto que se guarda. Lo contrario de `blocks`. */
export function source(all: Block[]): string {
  const out: string[] = [];
  for (const block of all) {
    if (block.kind === 'heading') {
      const text = line(block.spans, true).trim();
      if (text !== '') out.push(`${'#'.repeat(block.level)} ${writeLead(block)}${text}`);
    } else if (block.kind === 'para') {
      const text = paragraph(block);
      if (text !== '') out.push(text);
    } else if (block.kind === 'toc') {
      out.push('{:toc}');
    } else if (block.kind === 'list') {
      const rows: string[] = [];
      list(block, 0, rows);
      // Dos listas seguidas del mismo tipo se leerían como una sola.
      out.push(rows.join('\n'));
    } else if (block.kind === 'quote') {
      const paras = block.paras
        .map((target) =>
          paragraph(target, false)
            .split('\n')
            .map((row) => `> ${row}`)
            .join('\n'),
        )
        .filter((text) => text !== '> ');
      if (paras.length > 0) out.push(paras.join('\n>\n'));
    } else if (block.kind === 'code') {
      out.push(`\`\`\`\n${block.text}\n\`\`\``);
    } else if (block.kind === 'rule') {
      out.push('---');
    } else if (block.rows.length > 0) {
      const cells = grid(block.rows);
      const rows = cells.map((row) => `| ${row.join(' | ')} |`);
      rows.splice(1, 0, `| ${cells[0].map(() => '---').join(' | ')} |`);
      out.push(rows.join('\n'));
    }
  }
  return out.join('\n\n');
}

/** Cuántas palabras tiene un texto. */
export function words(text: string): number {
  return text.match(/[\p{L}\p{N}]+(?:['’-][\p{L}\p{N}]+)*/gu)?.length ?? 0;
}

/** Un título en minúsculas y sin acentos, para encontrar el artículo enlazado. */
export function titleKey(title: string): string {
  return title
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/\s+/g, ' ')
    .trim();
}
