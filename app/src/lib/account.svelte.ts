// La cuenta en varios dispositivos, vista desde la interfaz. Hoy son datos de
// prueba: las funciones tienen la forma de las llamadas que se han pedido al
// núcleo (`.claude/propuestas/pantallas-varios-dispositivos.md`, apartado 8).
// Cuando lleguen, solo cambia este archivo: las pantallas no se tocan.
// Solo se usa con `READY.devices`, que en la web publicada está apagado.

import type { Invite } from './api';
import { i18n } from './i18n.svelte';

/** Si la cuenta tiene sus 12 palabras y si ya las apuntó. */
export interface PhraseStatus {
  state: 'none' | 'pending' | 'confirmed';
  /** Idioma de la lista de palabras, fijo desde que se crearon. */
  lang: string;
  /** Cuándo se confirmaron. */
  confirmedAt: number | null;
}

/** Tipo de equipo, para el icono. */
export type DeviceKind = 'desktop' | 'laptop';

export interface Device {
  id: string;
  /** Lo pone la persona; solo lo ve ella. */
  name: string;
  /** Navegador y sistema, tal como se detectó: «Chrome en Windows». */
  browser: string;
  kind: DeviceKind;
  thisOne: boolean;
  added: number;
  lastSeen: number;
  online: boolean;
  revoked: boolean;
  revokedAt: number | null;
}


/** Añadir desde el dispositivo que ya está dentro (`startLink` y sus eventos). */
export type LinkState =
  | { step: 'code'; code: string; expires: number }
  | { step: 'peer'; browser: string; kind: DeviceKind; check: string }
  | { step: 'done'; device: string }
  | { step: 'failed'; reason: 'expired' | 'rejected' | 'full' };

/** Entrar desde el dispositivo nuevo (`joinWithCode` y sus eventos). */
export type JoinState =
  | { step: 'connecting' }
  | { step: 'check'; check: string }
  | { step: 'failed'; reason: 'invalid' | 'expired' | 'offline' | 'full' | 'rejected' };

/** Copia del historial en un dispositivo recién añadido (`syncProgress`). */
export interface SyncItem {
  kind: 'server' | 'dm' | 'notes';
  id: string;
  name: string;
  state: 'done' | 'copying' | 'waiting';
}
export interface SyncProgress {
  total: number;
  done: number;
  items: SyncItem[];
  paused: boolean;
  /** Por qué está en pausa. */
  reason: 'peer-offline' | 'offline' | null;
  /** Archivos que aún no están aquí (`filesPending`). */
  files: { count: number; bytes: number };
  /** Copiando todos los archivos: 0 a 1. */
  filesCopy: number | null;
}

/** Lo que perdería quitar un dispositivo (`revokePreview`), antes de quitarlo. */
export interface RevokePreview {
  /** Lo que escribió ese dispositivo después del corte: desaparece para todos. */
  lostMessages: { log: string; name: string; kind: 'server' | 'dm'; count: number; mine: number }[];
  invites: {
    mine: number;
    /** En los servidores que alojaba, las de todos (decisión 9). */
    byServer: { server: string; name: string; count: number; joined: string[] }[];
  };
  onlyFiles: { count: number; bytes: number; list: string[] };
  hostedServers: { id: string; name: string }[];
  profile: { name: string; status: string; photo: string | null; doubtful: boolean };
}

/** Máximo de dispositivos activos por cuenta (decisión 4 de la parte 3). */
export const MAX_DEVICES = 8;

const DAY = 86_400_000;
const HOUR = 3_600_000;
const now = Date.now();

const WORDS: Record<string, string[]> = {
  es: ['faro', 'nube', 'sello', 'lápiz', 'marea', 'trigo', 'cometa', 'ancla', 'bosque', 'violín', 'arce', 'linterna'],
  en: ['harbor', 'cloud', 'stamp', 'pencil', 'tide', 'wheat', 'comet', 'anchor', 'forest', 'violin', 'maple', 'lantern'],
};

/** Quita tildes, mayúsculas y espacios: así se comparan las palabras. */
export function plain(word: string): string {
  return word.normalize('NFKD').replace(/\p{M}/gu, '').trim().toLowerCase();
}

/** Espera de prueba, para ver los estados de carga. */
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

const SNOOZE = 'friendzz.palabras.esconder';

class Account {
  phrase = $state<PhraseStatus>({ state: 'pending', lang: i18n.locale === 'es' ? 'es' : 'en', confirmedAt: null });
  devices = $state<Device[]>([
    {
      id: 'd1',
      name: 'Sobremesa de casa',
      browser: 'Chrome en Linux',
      kind: 'desktop',
      thisOne: true,
      added: now - 210 * DAY,
      lastSeen: now,
      online: true,
      revoked: false,
      revokedAt: null,
    },
    {
      id: 'd2',
      name: 'Portátil del trabajo',
      browser: 'Edge en Windows',
      kind: 'laptop',
      thisOne: false,
      added: now - 12 * DAY,
      lastSeen: now - 3 * DAY - 2 * HOUR,
      online: false,
      revoked: false,
      revokedAt: null,
    },
    {
      id: 'd3',
      name: 'Chrome en macOS',
      browser: 'Chrome en macOS',
      kind: 'laptop',
      thisOne: false,
      added: now - 2 * DAY,
      lastSeen: now - 4 * 60_000,
      online: true,
      revoked: false,
      revokedAt: null,
    },
    {
      id: 'd0',
      name: 'Portátil viejo',
      browser: 'Chrome en Windows',
      kind: 'laptop',
      thisOne: false,
      added: now - 400 * DAY,
      lastSeen: now - 95 * DAY,
      online: false,
      revoked: true,
      revokedAt: now - 90 * DAY,
    },
  ]);
  /** La ventana abierta de la cuenta, desde cualquier sitio. */
  dialog = $state<null | { kind: 'phrase' } | { kind: 'add' } | { kind: 'remove'; device: string }>(null);
  /** Aviso en los demás dispositivos propios: se ha añadido uno (decisión 10). */
  added = $state<{ device: string; at: number } | null>(null);
  /** Este dispositivo ya no es de la cuenta: se quitó desde aquí o desde otro. */
  removedHere = $state<{ at: number; fromHere: boolean } | null>(null);
  #voided = $state<Record<string, string[]>>({});
  link = $state<LinkState | null>(null);
  /** El dispositivo nuevo está entrando con un código. */
  joining = $state(false);
  join = $state<JoinState | null>(null);
  sync = $state<SyncProgress | null>(null);
  #timers: ReturnType<typeof setTimeout>[] = [];
  /** Hasta cuándo está escondido el aviso de las palabras. */
  snoozedUntil = $state(Number(localStorage.getItem(SNOOZE)) || 0);

  get active() {
    return this.devices.filter((d) => !d.revoked);
  }

  /** El aviso de arriba: palabras sin apuntar y no escondido hoy. */
  get nag() {
    return this.phrase.state === 'pending' && Date.now() >= this.snoozedUntil;
  }

  /** Esconde el aviso hasta mañana a primera hora (decisión 3 del apartado 9). */
  snooze() {
    const tomorrow = new Date();
    tomorrow.setHours(24, 0, 0, 0);
    this.snoozedUntil = tomorrow.getTime();
    try {
      localStorage.setItem(SNOOZE, String(this.snoozedUntil));
    } catch {
      // Sin almacenamiento, dura hasta recargar.
    }
  }

  // ---- Llamadas al núcleo (de prueba) ----

  /** `showPhrase()`: solo mientras no se han confirmado. */
  async showPhrase(): Promise<string[]> {
    await wait(300);
    if (this.phrase.state !== 'pending') throw new Error('Las palabras ya se confirmaron');
    return WORDS[this.phrase.lang] ?? WORDS.en;
  }

  /** `checkWords({posición: palabra})`: las posiciones que fallan. */
  async checkWords(words: Record<number, string>): Promise<number[]> {
    await wait(250);
    const list = WORDS[this.phrase.lang] ?? WORDS.en;
    return Object.entries(words)
      .filter(([pos, word]) => plain(list[Number(pos)]) !== plain(word))
      .map(([pos]) => Number(pos));
  }

  /** `checkPhrase(palabras)`: las 12 enteras. Las posiciones que fallan. */
  async checkPhrase(words: string[]): Promise<number[]> {
    return this.checkWords(Object.fromEntries(words.map((w, i) => [i, w])));
  }

  /** `normalizeWord`: si una palabra existe en alguna lista. De prueba, en
   * cualquiera de las dos listas de ejemplo o con aspecto de palabra. */
  wordExists(word: string): boolean {
    const p = plain(word);
    if (!p) return true;
    return Object.values(WORDS).some((l) => l.some((w) => plain(w) === p)) || /^[a-z]{3,8}$/.test(p);
  }

  /** Tras la comprobación: ya no se vuelven a enseñar. */
  async confirmPhrase() {
    await wait(200);
    this.phrase = { ...this.phrase, state: 'confirmed', confirmedAt: Date.now() };
  }

// ---- Aviso de dispositivo añadido ----

  /** De prueba: llega el aviso de que se añadió uno. */
  simulateAdded() {
    const device = this.active.find((d) => !d.thisOne);
    if (device) this.added = { device: device.id, at: Date.now() - 2 * 60_000 };
  }

  // ---- Quitar ----

  /** `revokePreview(dispositivo, palabras, corte)`: no quita nada. */
  async revokePreview(id: string, words: string[], cut: number | null): Promise<RevokePreview | number[]> {
    const wrong = await this.checkPhrase(words);
    if (wrong.length) return wrong;
    await wait(900);
    const device = this.devices.find((d) => d.id === id);
    // Cuanto antes el corte, más se pierde.
    const extra = cut ? Math.max(0, Math.round((Date.now() - cut) / DAY)) * 2 : 0;
    return {
      lostMessages: device?.thisOne
        ? []
        : [
            { log: 'l1', name: 'Amigos del monte', kind: 'server', count: 3 + extra, mine: 1 },
            { log: 'l2', name: 'Nora', kind: 'dm', count: 1 + Math.round(extra / 2), mine: 0 },
          ],
      invites: {
        mine: 2,
        byServer: [{ server: 'v1', name: 'Club de lectura', count: 5, joined: ['Teo Martín'] }],
      },
      onlyFiles: { count: 3, bytes: 48_234_496, list: ['ruta-picos.gpx', 'IMG_2041.jpg', 'presupuesto-cabaña.pdf'] },
      hostedServers: [{ id: 'v1', name: 'Club de lectura' }],
      profile: { name: 'Prueba UI', status: 'De ruta este finde', photo: null, doubtful: id === 'd2' },
    };
  }

  /** `revoke(dispositivo, palabras, corte, perfil)`. */
  async revoke(id: string) {
    await wait(1200);
    const device = this.devices.find((d) => d.id === id);
    if (!device) return;
    device.revoked = true;
    device.revokedAt = Date.now();
    device.online = false;
    if (this.added?.device === id) this.added = null;
  }

  /** Con el motor llega solo; de prueba, al cerrar la ventana de quitar este. */
  endHere(fromHere: boolean) {
    this.removedHere = { at: Date.now(), fromHere };
  }

  // ---- Invitaciones anuladas ----

  /** De prueba: añade a la lista una invitación anulada por quitar un dispositivo. */
  demoInvites(server: string, found: Invite[]): Invite[] {
    const gone = this.#voided[server] ?? [];
    const demo: Invite = {
      id: `anulada-${server}`,
      code: '',
      created: Date.now() - 4 * DAY,
      expires: Date.now() + 3 * DAY,
      maxUses: 10,
      uses: 3,
      voided: 'device_removed',
    };
    return gone.includes(demo.id) ? found : [...found, demo];
  }

  dismissVoided(server: string, id: string) {
    this.#voided[server] = [...(this.#voided[server] ?? []), id];
  }

  // ---- Añadir: en el dispositivo que ya está dentro ----

  /** `startLink(palabras)`: comprueba las palabras y da un código de un solo uso. */
  async startLink(words: string[]): Promise<number[]> {
    const wrong = await this.checkPhrase(words);
    if (wrong.length) return wrong;
    if (this.active.length >= MAX_DEVICES) {
      this.link = { step: 'failed', reason: 'full' };
      return [];
    }
    this.link = { step: 'code', code: 'fzl_7Qm2-KpX9-a4Rt-Zw8e', expires: Date.now() + 10 * 60_000 };
    // De prueba: el otro se conecta a los 6 segundos.
    this.#later(6000, () => {
      if (this.link?.step === 'code')
        this.link = { step: 'peer', browser: 'Chrome en Windows', kind: 'laptop', check: '4817' };
    });
    return [];
  }

  /** `confirmLink(sí o no)`. */
  async confirmLink(ok: boolean) {
    await wait(400);
    if (!ok) {
      this.link = { step: 'failed', reason: 'rejected' };
      return;
    }
    this.devices.push({
      id: `d${this.devices.length + 1}`,
      name: 'Chrome en Windows',
      browser: 'Chrome en Windows',
      kind: 'laptop',
      thisOne: false,
      added: Date.now(),
      lastSeen: Date.now(),
      online: true,
      revoked: false,
      revokedAt: null,
    });
    this.link = { step: 'done', device: 'Chrome en Windows' };
  }

  /** El código caducó sin que nadie lo usara. */
  expireLink() {
    if (this.link?.step === 'code') this.link = { step: 'failed', reason: 'expired' };
  }

  cancelLink() {
    this.#clear();
    this.link = null;
  }

  // ---- Añadir: en el dispositivo nuevo ----

  /** `joinWithCode(código)`. De prueba: `fzl_` vale; `fzl_caducado`, `fzl_cerrado`
   * y `fzl_lleno` dan cada error; cualquier otra cosa no es un código. */
  async joinWithCode(code: string) {
    this.#clear();
    this.join = { step: 'connecting' };
    await wait(1200);
    const c = code.trim();
    if (!c.startsWith('fzl_')) return void (this.join = { step: 'failed', reason: 'invalid' });
    if (c.includes('caducado')) return void (this.join = { step: 'failed', reason: 'expired' });
    if (c.includes('cerrado')) return void (this.join = { step: 'failed', reason: 'offline' });
    if (c.includes('lleno')) return void (this.join = { step: 'failed', reason: 'full' });
    this.join = { step: 'check', check: '4817' };
    // De prueba: el otro dispositivo dice que sí a los 5 segundos.
    this.#later(5000, () => {
      if (this.join?.step !== 'check') return;
      this.join = null;
      this.joining = false;
      this.startSync();
    });
  }

  cancelJoin() {
    this.#clear();
    this.join = null;
  }

  // ---- Copia del historial ----

  /** De prueba: empieza una copia que avanza sola. */
  startSync() {
    const names: [SyncItem['kind'], string][] = [
      ['notes', 'Notas privadas'],
      ['server', 'Amigos del monte'],
      ['dm', 'Nora'],
      ['server', 'Club de lectura'],
      ['dm', 'Leo'],
      ['server', 'Piso compartido'],
      ['dm', 'Mika'],
      ['dm', 'Inés'],
      ['server', 'Fotografía'],
      ['dm', 'Dani'],
    ];
    this.sync = {
      total: names.length,
      done: 0,
      items: names.map(([kind, name], i) => ({ kind, id: `s${i}`, name, state: i === 0 ? 'copying' : 'waiting' })),
      paused: false,
      reason: null,
      files: { count: 214, bytes: 1_288_490_189 },
      filesCopy: null,
    };
    this.#tick();
  }

  #tick() {
    this.#later(1500, () => {
      const s = this.sync;
      if (!s || s.paused) return;
      const current = s.items.findIndex((i) => i.state === 'copying');
      if (current === -1) return;
      s.items[current].state = 'done';
      s.done += 1;
      if (current + 1 < s.items.length) {
        s.items[current + 1].state = 'copying';
        this.#tick();
      }
    });
  }

  /** De prueba: el otro dispositivo se cierra, o vuelve. */
  pauseSync(paused = true) {
    if (!this.sync) return;
    this.sync.paused = paused;
    this.sync.reason = paused ? 'peer-offline' : null;
    if (!paused) this.#tick();
  }

  /** `copyAllFiles()`. */
  copyAllFiles() {
    if (!this.sync) return;
    this.sync.filesCopy = 0;
    const step = () =>
      this.#later(400, () => {
        const s = this.sync;
        if (!s || s.filesCopy === null) return;
        s.filesCopy = Math.min(1, s.filesCopy + 0.08);
        if (s.filesCopy < 1) step();
        else s.files = { count: 0, bytes: 0 };
      });
    step();
  }

  dismissSync() {
    this.sync = null;
  }

  #later(ms: number, fn: () => void) {
    this.#timers.push(setTimeout(fn, ms));
  }
  #clear() {
    this.#timers.forEach(clearTimeout);
    this.#timers = [];
  }

  async renameDevice(id: string, name: string) {
    await wait(150);
    const device = this.devices.find((d) => d.id === id);
    if (device) device.name = name;
  }
}

export const account = new Account();

// En desarrollo, `?dispositivos=nuevo` enseña cómo entra un dispositivo nuevo.
if (import.meta.env.DEV && new URLSearchParams(location.search).get('dispositivos') === 'nuevo') {
  account.joining = true;
}

// En desarrollo, para revisar estados desde la consola del navegador.
if (import.meta.env.DEV) (globalThis as { cuenta?: Account }).cuenta = account;

/** «hace 3 días», «hace un momento», en el idioma elegido. */
export function ago(ts: number): string {
  const diff = (ts - Date.now()) / 1000;
  const rtf = new Intl.RelativeTimeFormat(i18n.locale, { numeric: 'auto' });
  const abs = Math.abs(diff);
  if (abs < 60) return rtf.format(0, 'second');
  if (abs < 3600) return rtf.format(Math.round(diff / 60), 'minute');
  if (abs < 86_400) return rtf.format(Math.round(diff / 3600), 'hour');
  if (abs < 30 * 86_400) return rtf.format(Math.round(diff / 86_400), 'day');
  if (abs < 365 * 86_400) return rtf.format(Math.round(diff / (30 * 86_400)), 'month');
  return rtf.format(Math.round(diff / (365 * 86_400)), 'year');
}
