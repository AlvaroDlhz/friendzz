import type { Activity } from './api';
import { dateFormat, i18n, t, tn } from './i18n.svelte';

// Los formatos de fecha se hacen una vez por idioma.
let made: { locale: string; time: Intl.DateTimeFormat; day: Intl.DateTimeFormat; dayWithYear: Intl.DateTimeFormat } | null =
  null;

function formats() {
  if (made?.locale !== i18n.locale) {
    made = {
      locale: i18n.locale,
      time: dateFormat({ hour: '2-digit', minute: '2-digit' }),
      day: dateFormat({ weekday: 'long', day: 'numeric', month: 'long' }),
      dayWithYear: dateFormat({ day: 'numeric', month: 'long', year: 'numeric' }),
    };
  }
  return made;
}

export function formatTime(ts: number): string {
  return formats().time.format(ts);
}

/** Un rato en minutos y segundos: `1:05`. */
export function formatClock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

export function sameDay(a: number, b: number): boolean {
  return new Date(a).toDateString() === new Date(b).toDateString();
}

export function formatDay(ts: number): string {
  const now = new Date();
  const date = new Date(ts);
  if (sameDay(ts, now.getTime())) return t('Hoy');
  if (sameDay(ts, now.getTime() - 86_400_000)) return t('Ayer');
  const { day, dayWithYear } = formats();
  const text = (date.getFullYear() === now.getFullYear() ? day : dayWithYear).format(date);
  return text.charAt(0).toUpperCase() + text.slice(1);
}

// Tonos apagados que se distinguen entre sí y contrastan con texto oscuro.
const AVATAR_COLORS = ['#e8a87c', '#8fc7a3', '#86b6e8', '#d9a3d6', '#e3c66b', '#f09a9a', '#7fd0cf'];

export function avatarColor(id: string): string {
  let hash = 0;
  for (let i = 0; i < 8 && i < id.length; i++) hash = (hash * 31 + id.charCodeAt(i)) >>> 0;
  return AVATAR_COLORS[hash % AVATAR_COLORS.length];
}

export function initial(name: string): string {
  return (Array.from(name.trim())[0] ?? '?').toUpperCase();
}

export async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export function statusLabel(status: string): string {
  switch (status) {
    case 'online':
      return t('En línea');
    case 'away':
      return t('Ausente');
    case 'dnd':
      return t('No molestar');
    case 'invisible':
      return t('Invisible');
    default:
      return t('Desconectado');
  }
}

/** Minúsculas y sin acentos, y a qué posición del original corresponde cada letra. */
function fold(text: string): { folded: string; at: number[] } {
  let folded = '';
  const at: number[] = [];
  for (let i = 0; i < text.length; i++) {
    const plain = text[i].normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
    for (const c of plain) {
      folded += c;
      at.push(i);
    }
  }
  return { folded, at };
}

/**
 * Un fragmento de `text` alrededor de la primera palabra buscada, partido en
 * trozos que coinciden con la búsqueda (`hit`) y trozos que no.
 */
export function excerpt(text: string, query: string, length = 140): { text: string; hit: boolean }[] {
  const flat = text.replace(/\s+/g, ' ').trim();
  const { folded, at } = fold(flat);
  const words = fold(query).folded.split(/\s+/).filter(Boolean);
  const marked = new Array<boolean>(flat.length).fill(false);
  let first = -1;
  for (const word of words) {
    for (let i = folded.indexOf(word); i !== -1; i = folded.indexOf(word, i + word.length)) {
      const from = at[i];
      const to = at[i + word.length - 1];
      for (let j = from; j <= to; j++) marked[j] = true;
      if (first === -1 || from < first) first = from;
    }
  }
  const start = first > 40 ? first - 30 : 0;
  const end = Math.min(flat.length, start + length);
  const parts: { text: string; hit: boolean }[] = [];
  if (start > 0) parts.push({ text: '…', hit: false });
  for (let i = start; i < end; i++) {
    const last = parts[parts.length - 1];
    if (last && last.hit === marked[i] && !(i === start && start > 0)) last.text += flat[i];
    else parts.push({ text: flat[i], hit: marked[i] });
  }
  if (end < flat.length) parts.push({ text: '…', hit: false });
  return parts;
}

/** «Jugando a …», o nada si no juega. */
export function playingLabel(activity: Activity | null | undefined): string {
  return activity ? t('Jugando a {game}', { game: activity.name }) : '';
}

/** Cuánto lleva jugando, en palabras. */
export function playingFor(activity: Activity, now = Date.now()): string {
  const minutes = Math.floor((now - activity.since) / 60_000);
  if (minutes < 1) return t('desde hace un momento');
  if (minutes < 60) return tn(minutes, 'desde hace {n} minuto', 'desde hace {n} minutos');
  return tn(Math.floor(minutes / 60), 'desde hace {n} hora', 'desde hace {n} horas');
}

/** Un error del motor, que llega en minúscula y sin punto, escrito como una frase. El nombre de la app va siempre en minúscula. */
export function sentence(text: string): string {
  const first = text.startsWith('friendzz') ? text : text.charAt(0).toLocaleUpperCase() + text.slice(1);
  return /[.!?…]$/.test(first) ? first : `${first}.`;
}
