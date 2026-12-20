// Las skills de la wiki: instrucciones en Markdown que se guardan tal cual, con
// una cabecera entre `---` que dice cómo se llaman y para qué sirven. El
// título sale de ahí, del `name`: no se pide dos veces.
import { t } from './i18n.svelte';

export interface Skill {
  name: string;
  description: string;
  /** El texto sin la cabecera. */
  body: string;
}

const HEAD = /^---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/;

/** Un valor de la cabecera: en su línea, o sangrado en las siguientes. */
function field(head: string, key: string): string {
  const lines = head.split(/\r?\n/);
  const at = lines.findIndex((line) => line.startsWith(`${key}:`));
  if (at < 0) return '';
  const first = lines[at].slice(key.length + 1).trim();
  const rest: string[] = [];
  for (let i = at + 1; i < lines.length && /^[ \t]+\S/.test(lines[i]); i++) rest.push(lines[i].trim());
  const text = [/^[>|][+-]?$/.test(first) ? '' : first, ...rest].filter(Boolean).join(' ');
  const quoted = /^(["'])([\s\S]*)\1$/.exec(text);
  return (quoted ? quoted[2] : text).trim();
}

export function readSkill(text: string): Skill {
  const head = HEAD.exec(text);
  if (!head) return { name: '', description: '', body: text };
  return {
    name: field(head[1], 'name'),
    description: field(head[1], 'description'),
    body: text.slice(head[0].length),
  };
}

/** Con lo que empieza una skill nueva. El cursor va tras `name: `. */
export function template(): string {
  return [
    '---',
    'name: ',
    'description: ',
    '---',
    '',
    `## ${t('Cuándo usarla')}`,
    '',
    `- ${t('En qué situaciones ayuda')}`,
    '',
    `## ${t('Instrucciones')}`,
    '',
    `1. ${t('Primer paso')}`,
    '',
  ].join('\n');
}

/** Cuántos caracteres cuenta el núcleo, que no son los de JavaScript. */
export const size = (text: string) => [...text].length;

/** Un nombre de archivo que vale en cualquier sistema. */
export function fileName(title: string): string {
  const clean = title
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 60);
  return `${clean || 'skill'}.md`;
}

/** El comienzo que manda el núcleo trae la cabecera: aquí se quita. */
export function summary(excerpt: string): string {
  return excerpt
    .replace(/^\s*(?:-{3,}\s*)?name:[\s\S]*?description:\s*/, '')
    .replace(/\s-{3,}(?=\s|$)/, ' ·')
    .trim();
}

// ── Borradores ──────────────────────────────────────────────────────────
// En esta pestaña y hasta que se publique: sobreviven a salir del editor, a
// cambiar de canal y a recargar.

const key = (chat: string, id: string) => `friendzz.skill:${chat}:${id}`;

export function loadDraft(chat: string, id: string): string | null {
  try {
    return sessionStorage.getItem(key(chat, id));
  } catch {
    return null;
  }
}

export function saveDraft(chat: string, id: string, text: string | null) {
  try {
    if (text === null) sessionStorage.removeItem(key(chat, id));
    else sessionStorage.setItem(key(chat, id), text);
  } catch {
    // Sin sitio o sin permiso: se sigue escribiendo igual.
  }
}
