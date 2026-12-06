// Lista de emojis de la app y los usados hace poco.

/** Un emoji: el carácter, su nombre y las palabras por las que se busca. */
export type Emoji = [char: string, name: string, words: string];
export interface EmojiGroup {
  name: string;
  emojis: Emoji[];
}

let loaded: Promise<EmojiGroup[]> | null = null;

/** La lista entera, por grupos. Se carga la primera vez que hace falta. */
export function emojiGroups(): Promise<EmojiGroup[]> {
  loaded ??= import('./emoji-data.json').then((m) => m.default as unknown as EmojiGroup[]);
  return loaded;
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
