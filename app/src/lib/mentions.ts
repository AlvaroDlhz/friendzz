// Menciones: a quién se puede mencionar en el chat abierto, cuáles lleva un
// texto que se va a enviar y cómo se pinta un mensaje que las tiene.

import type { Message } from './api';
import { pieces } from './links';

/** Alguien a quien se puede mencionar. */
export interface Mentionable {
  id: string;
  /** Su @ tal como se ve aquí, sin la arroba. */
  handle: string;
  name: string;
}

/** Una mención que acompaña a un mensaje al enviarlo. */
export interface MentionArg {
  start: number;
  len: number;
  /** Ausente para mencionar a todos. */
  id?: string;
}

/** Un trozo de un mensaje: texto, enlace o mención. */
export interface Part {
  text: string;
  url?: string;
  mention?: { me: boolean };
}

/** Palabras que mencionan a todos, en los idiomas de la app. */
const EVERYONE = new Set(['todos', 'all', 'everyone', 'here', 'tous', 'alle', 'tutti']);

/** Una arroba que empieza palabra, con lo que la sigue. */
const TOKEN = /(?<![\p{L}\p{N}_.@])@([a-z0-9_.]+(?:#[0-9a-f]{4})?)/giu;

/**
 * Las menciones que hay en `text`: cada `@algo` que coincide con el @ de
 * alguien del chat o, si `everyone`, con una palabra para todos. El punto
 * final de una frase no cuenta como parte del @.
 */
export function scan(text: string, people: Mentionable[], everyone: boolean): MentionArg[] {
  if (!text.includes('@')) return [];
  const byHandle = new Map(people.map((p) => [p.handle.toLowerCase(), p]));
  const out: MentionArg[] = [];
  for (const match of text.matchAll(TOKEN)) {
    let word = match[1].toLowerCase();
    for (;;) {
      const person = byHandle.get(word);
      if (person) {
        out.push({ start: match.index, len: word.length + 1, id: person.id });
        break;
      }
      if (everyone && EVERYONE.has(word)) {
        out.push({ start: match.index, len: word.length + 1 });
        break;
      }
      if (!word.endsWith('.')) break;
      word = word.slice(0, -1);
    }
  }
  return out.slice(0, 50);
}

/**
 * Parte un mensaje en texto, enlaces y menciones. Cada mención enseña el @
 * que esa persona tiene ahora; si ya no está en el chat, lo que se escribió.
 */
export function parts(msg: Message, people: Mentionable[]): Part[] {
  if (msg.mentions.length === 0) return pieces(msg.text);
  const byId = new Map(people.map((p) => [p.id, p]));
  const out: Part[] = [];
  let at = 0;
  for (const m of msg.mentions) {
    if (m.start < at) continue;
    if (m.start > at) out.push(...pieces(msg.text.slice(at, m.start)));
    const person = m.id ? byId.get(m.id) : undefined;
    out.push({
      text: person ? `@${person.handle}` : msg.text.slice(m.start, m.start + m.len),
      mention: { me: m.me },
    });
    at = m.start + m.len;
  }
  if (at < msg.text.length) out.push(...pieces(msg.text.slice(at)));
  return out;
}

/** El texto de un mensaje con los @ que valen ahora, para editarlo. */
export function plain(msg: Message, people: Mentionable[]): string {
  return parts(msg, people)
    .map((p) => p.text)
    .join('');
}

/**
 * Si el cursor está escribiendo una mención (`@` y lo que lleve detrás, sin
 * espacios), dónde empieza y qué se ha escrito de ella.
 */
export function typing(text: string, caret: number): { start: number; query: string } | null {
  const before = text.slice(0, caret);
  const match = /(?<![\p{L}\p{N}_.@])@([^\s@]{0,24})$/u.exec(before);
  return match ? { start: match.index, query: match[1].toLowerCase() } : null;
}

/** Texto en minúsculas y sin acentos, para comparar. */
function fold(text: string): string {
  return text
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase();
}

/** A quién sugerir para lo que se lleva escrito de una mención. */
export function suggest(people: Mentionable[], query: string, limit = 8): Mentionable[] {
  const q = fold(query);
  const rank = (p: Mentionable) =>
    p.handle.startsWith(q) ? 0 : fold(p.name).startsWith(q) ? 1 : fold(p.name).includes(q) ? 2 : 3;
  return people
    .map((p) => ({ p, r: rank(p) }))
    .filter((x) => x.r < 3)
    .sort((a, b) => a.r - b.r || a.p.name.localeCompare(b.p.name))
    .slice(0, limit)
    .map((x) => x.p);
}
