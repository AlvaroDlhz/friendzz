// El formato de los artículos de la wiki: un Markdown pequeño que se
// convierte en piezas, nunca en HTML, así que nada de lo que alguien escriba
// puede colarse como código en la página.
import { pieces } from './links';

export type Inline =
  | { kind: 'text'; text: string }
  | { kind: 'strong'; text: string }
  | { kind: 'em'; text: string }
  | { kind: 'code'; text: string }
  | { kind: 'link'; text: string; url: string }
  /** Enlace a otro artículo de la misma wiki, por su título. */
  | { kind: 'wiki'; text: string; title: string };

export type Block =
  | { kind: 'heading'; level: 1 | 2 | 3; items: Inline[] }
  | { kind: 'para'; items: Inline[] }
  | { kind: 'list'; ordered: boolean; rows: Inline[][] }
  | { kind: 'quote'; items: Inline[] }
  | { kind: 'code'; text: string }
  | { kind: 'rule' };

const MARKS =
  /`([^`\n]+)`|\[\[([^[\]\n|]+)(?:\|([^[\]\n]+))?\]\]|\[([^[\]\n]+)\]\((https?:\/\/[^\s()]+)\)|\*\*([^*\n]+)\*\*|\*([^*\s][^*\n]*)\*/g;

/** Parte una línea en texto normal, negritas, enlaces y demás. */
export function inline(text: string): Inline[] {
  const out: Inline[] = [];
  const plain = (chunk: string) => {
    for (const piece of pieces(chunk)) {
      out.push(
        piece.url
          ? { kind: 'link', text: piece.text, url: piece.url }
          : { kind: 'text', text: piece.text },
      );
    }
  };
  let at = 0;
  for (const m of text.matchAll(MARKS)) {
    if (m.index > at) plain(text.slice(at, m.index));
    at = m.index + m[0].length;
    if (m[1] !== undefined) out.push({ kind: 'code', text: m[1] });
    else if (m[2] !== undefined) {
      const title = m[2].trim();
      out.push({ kind: 'wiki', title, text: (m[3] ?? title).trim() });
    } else if (m[4] !== undefined) out.push({ kind: 'link', text: m[4], url: m[5] });
    else if (m[6] !== undefined) out.push({ kind: 'strong', text: m[6] });
    else out.push({ kind: 'em', text: m[7] });
  }
  if (at < text.length) plain(text.slice(at));
  return out;
}

const BULLET = /^\s*[-*•]\s+(.*)$/;
const NUMBER = /^\s*\d{1,3}[.)]\s+(.*)$/;
const HEADING = /^(#{1,3})\s+(.*?)\s*#*$/;

/** Convierte el texto de un artículo en bloques: títulos, párrafos, listas… */
export function blocks(source: string): Block[] {
  const out: Block[] = [];
  const lines = source.replace(/\r\n?/g, '\n').split('\n');
  let para: string[] = [];
  const flush = () => {
    if (para.length > 0) out.push({ kind: 'para', items: inline(para.join('\n')) });
    para = [];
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
        items: inline(heading[2]),
      });
      continue;
    }
    if (/^\s*(-{3,}|\*{3,})\s*$/.test(line)) {
      flush();
      out.push({ kind: 'rule' });
      continue;
    }
    const mark = BULLET.test(line) ? BULLET : NUMBER.test(line) ? NUMBER : null;
    if (mark) {
      flush();
      const rows: Inline[][] = [];
      for (; i < lines.length && mark.test(lines[i]); i++) rows.push(inline(mark.exec(lines[i])![1]));
      i--;
      out.push({ kind: 'list', ordered: mark === NUMBER, rows });
      continue;
    }
    if (/^\s*>\s?/.test(line)) {
      flush();
      const quote: string[] = [];
      for (; i < lines.length && /^\s*>\s?/.test(lines[i]); i++) {
        quote.push(lines[i].replace(/^\s*>\s?/, ''));
      }
      i--;
      out.push({ kind: 'quote', items: inline(quote.join('\n')) });
      continue;
    }
    para.push(line.trim());
  }
  flush();
  return out;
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
