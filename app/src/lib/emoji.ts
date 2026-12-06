// Lista de emojis de la app y los usados hace poco.
import type { Locale } from './i18n.svelte';

/** Un emoji: el carácter, su nombre y las palabras por las que se busca. */
export type Emoji = [char: string, name: string, words: string];
export interface EmojiGroup {
  name: string;
  emojis: Emoji[];
}

const FILES: Record<Locale, () => Promise<{ default: unknown }>> = {
  es: () => import('./emoji/es.json'),
  en: () => import('./emoji/en.json'),
  fr: () => import('./emoji/fr.json'),
  de: () => import('./emoji/de.json'),
  pt: () => import('./emoji/pt.json'),
  it: () => import('./emoji/it.json'),
};
const loaded = new Map<Locale, Promise<EmojiGroup[]>>();

/**
 * La lista entera, por grupos y con los nombres en ese idioma. Se carga la
 * primera vez que hace falta.
 */
export function emojiGroups(locale: Locale): Promise<EmojiGroup[]> {
  let list = loaded.get(locale);
  if (!list) {
    list = FILES[locale]().then((m) => m.default as EmojiGroup[]);
    // Si falla (sin el archivo a mano), que se pueda reintentar.
    list.catch(() => loaded.delete(locale));
    loaded.set(locale, list);
  }
  return list;
}

/** Texto en minúsculas y sin acentos, para comparar al buscar. */
export function fold(text: string): string {
  return text
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase();
}

const RECENT_KEY = 'friendzz.emoji.recent';
const MAX_RECENT = 24;

/** Los usados hace poco, del último al más antiguo. */
export function recentEmojis(): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]');
    return Array.isArray(saved) ? saved.filter((e) => typeof e === 'string') : [];
  } catch {
    return [];
  }
}

export function rememberEmoji(emoji: string): void {
  const next = [emoji, ...recentEmojis().filter((e) => e !== emoji)].slice(0, MAX_RECENT);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Sin sitio donde guardarlo no pasa nada: solo no se recuerda.
  }
}
