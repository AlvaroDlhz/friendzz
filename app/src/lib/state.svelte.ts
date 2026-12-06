// Estado de la interfaz. La verdad está en el nodo; aquí solo se guarda lo
// que se muestra y se refresca cuando el nodo avisa de cambios.

import { t, tError } from './i18n.svelte';
import { onFileEvent } from './files.svelte';
import { stickers } from './stickers.svelte';
import { hasLink } from './links';
import {
  call,
  onEvent,
  type Channel,
  type Contact,
  type Me,
  type LinkItem,
  type Member,
  type Message,
  type NodeEvent,
  type BoardEntry,
  type VoiceState,
  type OwnStatus,
  type Server,
} from './api';

export type View =
  | { kind: 'home' }
  | { kind: 'dm'; chat: string }
  | { kind: 'server'; server: string; channel: string | null };

/** Qué se ve en un chat: la conversación o uno de sus artefactos. */
export type Tab = 'chat' | 'board' | 'media';
export type MediaKind = 'image' | 'video' | 'file' | 'link';
export interface MediaCounts {
  images: number;
  videos: number;
  files: number;
  links: number;
}
export const MEDIA_PAGE = 60;
export const LINK_PAGE = 40;

/** Avisos del tablero del chat abierto, para quien lo esté mostrando. */
export type BoardEvent =
  | { type: 'items'; items: BoardEntry[] }
  | { type: 'live'; peer: string; data: string };

export type Dialog =
  | null
  | 'contact'
  | 'server'
  | 'invite'
  | 'channel'
  | 'settings'
  | 'serverSettings';

/** Secciones de los ajustes de un servidor. */
export type ServerSection = 'general' | 'channels' | 'members' | 'invites' | 'you';

/** Secciones de los ajustes del programa. */
export type SettingsSection = 'profile' | 'language' | 'media' | 'privacy' | 'security' | 'about';

const PAGE = 80;
/** Resultados que trae cada tanda de una búsqueda. */
export const SEARCH_PAGE = 30;
/** Canal implícito de las conversaciones directas. */
const DM_CHANNEL = '0'.repeat(32);

class AppState {
  ready = $state(false);
  fatal = $state<string | null>(null);

  me = $state<Me | null>(null);
  contacts = $state<Contact[]>([]);
  /** Mi chat de notas privadas: una conversación solo conmigo. */
  notesChat = $state<string | null>(null);
  servers = $state<Server[]>([]);
  channels = $state<Channel[]>([]);
  voice = $state<VoiceState>({ current: null, participants: [] });
  /** Alguien usa una versión más nueva: hay cosas que aquí no se ven. */
  outdated = $state(false);
  /** Quién está hablando ahora mismo, por su id. */
  speaking = $state<Record<string, boolean>>({});
  /** Nivel del micrófono (0 a 1) durante la prueba. */
  micLevel = $state(0);
  /** Nombres del canal de voz en el que estoy y de su servidor. */
  voiceLabel = $state<{ channel: string; server: string } | null>(null);
  members = $state<Member[]>([]);

  view = $state<View>({ kind: 'home' });
  messages = $state<Message[]>([]);
  messagesLoading = $state(false);
  hasOlder = $state(false);
  /** Sube cada vez que llega un mensaje al chat abierto. */
  arrivals = $state(0);
  /** Artefactos activados en el chat abierto. */
  artifacts = $state<string[]>([]);
  tab = $state<Tab>('chat');
  /** Adjuntos que hay en el chat abierto, por tipo. */
  mediaCounts = $state<MediaCounts>({ images: 0, videos: 0, files: 0, links: 0 });
  /** Cambia cada vez que llega o se borra un adjunto del chat abierto. */
  mediaVersion = $state(0);
  /** El tablero que está en pantalla, si lo hay, recibe aquí sus avisos. */
  boardListener: ((event: BoardEvent) => void) | null = null;

  /** Imágenes descargadas (fotos e iconos), por huella, como `data:` URL. */
  images = $state<Record<string, string>>({});

  unread = $state<Record<string, number>>({});
  dialog = $state<Dialog>(null);
  /** Sección con la que se abren los ajustes del servidor. */
  serverSection = $state<ServerSection>('general');
  /** Sección de los ajustes del programa que se abre o está abierta. */
  settingsSection = $state<SettingsSection>('profile');
  toast = $state<{ text: string; kind: 'ok' | 'error' } | null>(null);

  #lastChannel: Record<string, string> = {};
  #lastTab: Record<string, Tab> = {};
  #refreshTimer: ReturnType<typeof setTimeout> | undefined;
  #toastTimer: ReturnType<typeof setTimeout> | undefined;
  #loadingImages = new Set<string>();

  /** Huella de la foto de cada usuario conocido. */
  avatars = $derived.by(() => {
    const map: Record<string, string> = {};
    for (const c of this.contacts) if (c.avatar) map[c.id] = c.avatar;
    for (const m of this.members) if (m.avatar) map[m.id] = m.avatar;
    if (this.me?.avatar) map[this.me.id] = this.me.avatar;
    return map;
  });

  get contact(): Contact | undefined {
    const v = this.view;
    return v.kind === 'dm' ? this.contacts.find((c) => c.chat === v.chat) : undefined;
  }

  /** Si el chat abierto es el de notas privadas. */
  get isNotes(): boolean {
    return this.view.kind === 'dm' && this.view.chat === this.notesChat;
  }

  get server(): Server | undefined {
    const v = this.view;
    return v.kind === 'server' ? this.servers.find((s) => s.id === v.server) : undefined;
  }

  get channel(): Channel | undefined {
    const v = this.view;
    return v.kind === 'server' ? this.channels.find((c) => c.id === v.channel) : undefined;
  }

  /** Clave del chat abierto, o `null` si no hay ninguno. */
  get chatKey(): string | null {
    const v = this.view;
    if (v.kind === 'dm') return v.chat;
    if (v.kind === 'server' && v.channel) return `${v.server}:${v.channel}`;
    return null;
  }

  /** Identificador del registro del chat abierto (conversación o servidor). */
  get chatId(): string | null {
    const v = this.view;
    if (v.kind === 'dm') return v.chat;
    if (v.kind === 'server') return v.server;
    return null;
  }

  serverUnread(server: string): number {
    // De un servidor silenciado no se avisa fuera de él.
    if (this.servers.find((s) => s.id === server)?.muted) return 0;
    let total = 0;
    for (const [key, n] of Object.entries(this.unread)) {
      if (key.startsWith(`${server}:`)) total += n;
    }
    return total;
  }

  get dmUnread(): number {
    return this.contacts.reduce((sum, c) => sum + (this.unread[c.chat] ?? 0), 0);
  }

  async init() {
    try {
      this.me = await call<Me>('me');
      await this.refresh();
      await this.#loadVoice();
      this.outdated = await call<boolean>('outdated');
      onEvent((e) => this.#handle(e));
      this.ready = true;
    } catch (e) {
      this.fatal = message(e);
    }
  }

  async refresh() {
    const v = this.view;
    const [me, contacts, servers, notes] = await Promise.all([
      call<Me>('me'),
      call<Contact[]>('contacts'),
      call<Server[]>('servers'),
      this.notesChat ?? call<string>('notes'),
    ]);
    this.me = me;
    this.notesChat = notes;
    this.contacts = contacts;
    this.servers = servers;
    // Salí del servidor que tenía abierto (o ya no existe aquí).
    if (v.kind === 'server' && !servers.some((s) => s.id === v.server)) {
      if (this.dialog === 'serverSettings') this.dialog = null;
      this.openHome();
      this.#syncImages();
      return;
    }
    if (v.kind === 'server') {
      const [channels, members] = await Promise.all([
        call<Channel[]>('channels', { server: v.server }),
        call<Member[]>('members', { server: v.server }),
      ]);
      if (this.view.kind === 'server' && this.view.server === v.server) {
        this.channels = channels;
        this.members = members;
        const first = channels.find((c) => c.kind === 'text');
        // Sin canal abierto, o con uno que se acaba de eliminar, se abre el primero.
        const open = this.view.channel;
        if ((!open || !channels.some((c) => c.id === open)) && first) {
          await this.openChannel(first.id);
        }
      }
    }
    this.#syncImages();
  }

  /** Descarga las imágenes en uso y suelta las que ya nadie usa. */
  #syncImages() {
    const used = new Set<string>(Object.values(this.avatars));
    for (const s of this.servers) if (s.icon) used.add(s.icon);
    for (const hash of Object.keys(this.images)) {
      if (!used.has(hash)) delete this.images[hash];
    }
    for (const hash of used) {
      if (hash in this.images || this.#loadingImages.has(hash)) continue;
      this.#loadingImages.add(hash);
      call<string | null>('blob', { id: hash })
        .then((url) => {
          if (url) this.images[hash] = url;
        })
        .catch(() => {})
        .finally(() => this.#loadingImages.delete(hash));
    }
  }

  /** Pone mi foto (JPEG en base64) o la quita con `null`. */
  async setAvatar(data: string | null) {
    await call('setAvatar', { data });
    await this.refresh();
  }

  async setStatus(status: OwnStatus, text: string) {
    await call('setStatus', { status, text });
    await this.refresh();
  }

  async setServerIcon(server: string, data: string | null) {
    await call('setServerIcon', { server, data });
    await this.refresh();
  }

  async renameServer(server: string, name: string) {
    await call('renameServer', { server, name });
    await this.refresh();
  }

  openHome() {
    this.view = { kind: 'home' };
    this.messages = [];
  }

  async openDm(chat: string) {
    this.view = { kind: 'dm', chat };
    await this.#loadMessages();
  }

  async openServer(server: string) {
    if (this.view.kind === 'server' && this.view.server === server) return;
    this.view = { kind: 'server', server, channel: null };
    this.channels = [];
    this.members = [];
    this.messages = [];
    try {
      const [channels, members] = await Promise.all([
        call<Channel[]>('channels', { server }),
        call<Member[]>('members', { server }),
      ]);
      if (this.view.kind !== 'server' || this.view.server !== server) return;
      this.channels = channels;
      this.members = members;
      this.#syncImages();
      const remembered = this.#lastChannel[server];
      const text = channels.filter((c) => c.kind === 'text');
      const target = text.find((c) => c.id === remembered) ?? text[0];
      if (target) await this.openChannel(target.id);
    } catch (e) {
      this.notify(message(e), 'error');
    }
  }

  async openChannel(channel: string) {
    if (this.view.kind !== 'server') return;
    this.view = { kind: 'server', server: this.view.server, channel };
    this.#lastChannel[this.view.server] = channel;
    await this.#loadMessages();
  }

  #chatArgs(): { chat: string; channel?: string } | null {
    const v = this.view;
    if (v.kind === 'dm') return { chat: v.chat };
    if (v.kind === 'server' && v.channel) return { chat: v.server, channel: v.channel };
    return null;
  }

  async #loadMessages() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    this.messages = [];
    this.hasOlder = false;
    this.messagesLoading = true;
    this.artifacts = [];
    this.tab = 'chat';
    this.mediaCounts = { images: 0, videos: 0, files: 0, links: 0 };
    delete this.unread[key];
    try {
      const [page] = await Promise.all([
        call<Message[]>('messages', { ...args, limit: PAGE }),
        this.#loadArtifacts(),
        this.#loadMedia(),
      ]);
      if (this.chatKey !== key) return;
      this.messages = page;
      this.hasOlder = page.length === PAGE;
      this.arrivals++;
    } catch (e) {
      this.notify(message(e), 'error');
    } finally {
      if (this.chatKey === key) this.messagesLoading = false;
    }
  }

  async #loadArtifacts() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    const artifacts = await call<string[]>('artifacts', args);
    if (this.chatKey !== key) return;
    this.artifacts = artifacts;
    // Cada chat recuerda en qué pestaña se dejó.
    const last = this.#lastTab[key];
    if (last && last !== 'chat' && artifacts.includes(last)) this.tab = last;
  }

  get hasMedia(): boolean {
    const c = this.mediaCounts;
    return c.images + c.videos + c.files + c.links > 0;
  }

  async #loadMedia() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    const counts = await call<MediaCounts>('mediaCounts', args);
    if (this.chatKey !== key) return;
    const first = !this.hasMedia;
    this.mediaCounts = counts;
    this.mediaVersion++;
    if (!this.hasMedia) {
      if (this.tab === 'media') this.tab = 'chat';
    } else if (first && this.tab === 'chat' && this.#lastTab[key] === 'media') {
      this.tab = 'media';
    }
  }

  /** Enlaces enviados en el chat abierto, del más reciente al más antiguo. */
  async links(query: string, before?: number): Promise<LinkItem[]> {
    const args = this.#chatArgs();
    if (!args) return [];
    return call<LinkItem[]>('links', { ...args, text: query, before, limit: LINK_PAGE });
  }

  /** Adjuntos de un tipo en el chat abierto, del más reciente al más antiguo. */
  async media(kind: MediaKind, query: string, before?: number): Promise<Message[]> {
    const args = this.#chatArgs();
    if (!args) return [];
    return call<Message[]>('media', { ...args, kind, text: query, before, limit: MEDIA_PAGE });
  }

  setTab(tab: Tab) {
    this.tab = tab;
    if (this.chatKey) this.#lastTab[this.chatKey] = tab;
  }

  /** Abre el tablero del chat, activándolo antes si aún no lo estaba. */
  async openBoard() {
    const args = this.#chatArgs();
    if (!args) return;
    if (!this.artifacts.includes('board')) {
      await call('addBoard', args);
      await this.#loadArtifacts();
    }
    if (this.artifacts.includes('board')) this.setTab('board');
  }

  /** Si un aviso del nodo es del chat y canal abiertos. */
  #isOpen(chat: string, channel: string): boolean {
    const args = this.#chatArgs();
    return !!args && args.chat === chat && (args.channel ?? DM_CHANNEL) === channel;
  }

  async loadOlder() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args || this.messages.length === 0) return;
    try {
      const page = await call<Message[]>('messages', {
        ...args,
        limit: PAGE,
        before: this.messages[0].ts,
      });
      if (this.chatKey !== key) return;
      this.messages = [...page, ...this.messages];
      this.hasOlder = page.length === PAGE;
    } catch (e) {
      this.notify(message(e), 'error');
    }
  }

  /** Mensajes del chat abierto que contienen `query`, del más reciente al más antiguo. */
  async search(query: string, before?: number): Promise<Message[]> {
    const args = this.#chatArgs();
    if (!args) return [];
    return call<Message[]>('search', { ...args, text: query, before, limit: SEARCH_PAGE });
  }

  /** Deja cargado el mensaje `id`, trayendo el historial desde él si hace falta. */
  async showMessage(id: string) {
    if (this.messages.some((m) => m.id === id)) return;
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    const context = PAGE / 2;
    const page = await call<Message[]>('messagesFrom', { ...args, id, limit: context });
    if (this.chatKey !== key) return;
    this.messages = page;
    this.hasOlder = page.findIndex((m) => m.id === id) === context;
  }

  async send(text: string, replyTo?: string) {
    const args = this.#chatArgs();
    if (!args) return;
    await call('sendMessage', { ...args, text, replyTo });
  }

  // ── Voz ─────────────────────────────────────────────────────────────

  async #loadVoice() {
    const voice = await call<VoiceState>('voice');
    // La cámara se apagó sola: se dice por qué, una vez.
    const failed = voice.current?.videoError;
    if (failed && failed !== this.voice.current?.videoError) {
      this.notify(t('La cámara se apagó: {reason}', { reason: tError(failed) }), 'error');
    }
    this.voice = voice;
    this.speaking = Object.fromEntries(
      voice.participants.filter((p) => p.speaking).map((p) => [p.id, true]),
    );
    if (!voice.current) this.voiceLabel = null;
  }

  /** Entra en un canal de voz del servidor abierto. */
  async joinVoice(channel: Channel) {
    if (this.view.kind !== 'server') return;
    const server = this.view.server;
    const current = this.voice.current;
    if (current?.server === server && current.channel === channel.id) return;
    await call('voiceJoin', { server, channel: channel.id });
    this.voiceLabel = { channel: channel.name, server: this.server?.name ?? '' };
    await this.#loadVoice();
  }

  async leaveVoice() {
    await call('voiceLeave');
    await this.#loadVoice();
  }

  async setVideo(on: boolean) {
    await call('videoSet', { on });
    await this.#loadVoice();
  }

  async setVoice(change: { muted?: boolean; deafened?: boolean }) {
    await call('voiceSet', change);
    await this.#loadVoice();
  }

  /** Chat y canal abiertos, para enviar un archivo. */
  get target() {
    return this.#chatArgs();
  }

  async edit(id: string, text: string) {
    if (this.chatId) await call('editMessage', { chat: this.chatId, id, text });
  }

  async remove(id: string) {
    if (this.chatId) await call('deleteMessage', { chat: this.chatId, id });
  }

  /** Pone la reacción si no la tenía, o la quita si ya era mía. */
  async toggleReaction(msg: Message, emoji: string) {
    if (!this.chatId) return;
    const mine = msg.reactions.some((r) => r.emoji === emoji && r.mine);
    await call('react', { chat: this.chatId, id: msg.id, emoji, on: !mine });
  }

  notify(text: string, kind: 'ok' | 'error' = 'ok') {
    this.toast = { text, kind };
    clearTimeout(this.#toastTimer);
    this.#toastTimer = setTimeout(() => (this.toast = null), kind === 'error' ? 6000 : 2500);
  }

  #scheduleRefresh() {
    clearTimeout(this.#refreshTimer);
    this.#refreshTimer = setTimeout(() => {
      this.refresh().catch((e) => this.notify(message(e), 'error'));
    }, 60);
  }

  #handle(event: NodeEvent) {
    switch (event.type) {
      case 'message': {
        const key =
          event.channel === DM_CHANNEL ? event.chat : `${event.chat}:${event.channel}`;
        if (key === this.chatKey) {
          this.#insert(event.message);
          if (event.message.file || hasLink(event.message.text)) {
            this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
          }
        } else if (!event.message.mine) {
          this.unread[key] = (this.unread[key] ?? 0) + 1;
        }
        if (event.channel === DM_CHANNEL) this.#scheduleRefresh();
        break;
      }
      case 'messageUpdated': {
        if (event.chat !== this.chatId) break;
        const updated = event.message;
        // Pudo cambiar de enlaces, o llegar su vista previa.
        if (hasLink(updated.text) || this.mediaCounts.links > 0) {
          this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
        }
        this.messages = this.messages.map((m) => {
          if (m.id === updated.id) return updated;
          // Las citas de este mensaje muestran el texto nuevo.
          if (m.replyTo?.id === updated.id) {
            return { ...m, replyTo: { ...m.replyTo, text: updated.text.slice(0, 140) } };
          }
          return m;
        });
        break;
      }
      case 'messageDeleted':
        if (event.chat !== this.chatId) break;
        if (this.hasMedia) this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
        this.messages = this.messages
          .filter((m) => m.id !== event.id)
          .map((m) =>
            m.replyTo?.id === event.id
              ? { ...m, replyTo: { ...m.replyTo, text: '', authorName: '', missing: true } }
              : m,
          );
        break;
      case 'profile':
        this.messages = this.messages.map((m) =>
          m.author === event.peer ? { ...m, authorName: event.name } : m,
        );
        this.#scheduleRefresh();
        break;
      case 'peerStatus':
      case 'changed':
        this.#scheduleRefresh();
        break;
      case 'outdated':
        this.outdated = true;
        break;
      case 'stickers':
        stickers.load().catch((e) => this.notify(message(e), 'error'));
        break;
      case 'joinDenied':
        break;
      case 'expelled':
        this.notify(t('Te han expulsado de «{name}»', { name: event.name }));
        this.#scheduleRefresh();
        break;
      case 'artifacts':
        if (this.#isOpen(event.chat, event.channel)) {
          this.#loadArtifacts().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'board':
        if (this.#isOpen(event.chat, event.channel)) {
          this.boardListener?.({ type: 'items', items: event.items });
        }
        break;
      case 'boardLive':
        if (this.#isOpen(event.chat, event.channel)) {
          this.boardListener?.({ type: 'live', peer: event.peer, data: event.data });
        }
        break;
      case 'file':
        onFileEvent(event);
        break;
      case 'voice':
        this.#loadVoice().catch((e) => this.notify(message(e), 'error'));
        break;
      case 'speaking':
        if (event.on) this.speaking[event.peer] = true;
        else delete this.speaking[event.peer];
        break;
      case 'micLevel':
        this.micLevel = event.level;
        break;
    }
  }

  /** Inserta un mensaje respetando el orden por fecha y sin duplicar. */
  #insert(msg: Message) {
    if (this.messages.some((m) => m.id === msg.id)) return;
    let i = this.messages.length;
    while (i > 0 && this.messages[i - 1].ts > msg.ts) i--;
    this.messages.splice(i, 0, msg);
    this.arrivals++;
  }
}

/** El texto de un error, en el idioma elegido. */
export function message(e: unknown): string {
  return tError(e instanceof Error ? e.message : String(e));
}

export const app = new AppState();
