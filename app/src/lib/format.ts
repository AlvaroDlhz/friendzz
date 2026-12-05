const time = new Intl.DateTimeFormat('es', { hour: '2-digit', minute: '2-digit' });
const day = new Intl.DateTimeFormat('es', { weekday: 'long', day: 'numeric', month: 'long' });
const dayWithYear = new Intl.DateTimeFormat('es', {
  day: 'numeric',
  month: 'long',
  year: 'numeric',
});

export function formatTime(ts: number): string {
  return time.format(ts);
}

export function sameDay(a: number, b: number): boolean {
  return new Date(a).toDateString() === new Date(b).toDateString();
}

export function formatDay(ts: number): string {
  const now = new Date();
  const date = new Date(ts);
  if (sameDay(ts, now.getTime())) return 'Hoy';
  if (sameDay(ts, now.getTime() - 86_400_000)) return 'Ayer';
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

const STATUS_LABELS: Record<string, string> = {
  online: 'En línea',
  away: 'Ausente',
  dnd: 'No molestar',
  invisible: 'Invisible',
  offline: 'Desconectado',
};

export function statusLabel(status: string): string {
  return STATUS_LABELS[status] ?? STATUS_LABELS.offline;
}
