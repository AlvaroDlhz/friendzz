// Estado de la interfaz. La verdad está en el nodo; aquí solo se guarda lo
// que se muestra y se refresca cuando el nodo avisa de cambios.

import { onFileEvent } from './files.svelte';
import {
  call,
  onEvent,
  type Channel,
  type Contact,
  type Me,
  type Member,
  type Message,
  type NodeEvent,
  type VoiceState,
  type OwnStatus,
  type Server,
} from './api';

export type View =
  | { kind: 'home' }
  | { kind: 'dm'; chat: string }
  | { kind: 'server'; server: string; channel: string | null };

export type Dialog =
  | null
  | 'contact'
  | 'server'
  | 'invite'
  | 'channel'
  | 'profile'
  | 'settings'
  | 'serverSettings';

const PAGE = 80;
/** Canal implícito de las conversaciones directas. */
const DM_CHANNEL = '0'.repeat(32);

class AppState {
  ready = $state(false);
  fatal = $state<string | null>(null);

  me = $state<Me | null>(null);
  contacts = $state<Contact[]>([]);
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

  /** Imágenes descargadas (fotos e iconos), por huella, como `data:` URL. */
  images = $state<Record<string, string>>({});

  unread = $state<Record<string, number>>({});
  dialog = $state<Dialog>(null);
  toast = $state<{ text: string; kind: 'ok' | 'error' } | null>(null);

  #lastChannel: Record<string, string> = {};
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
    const [me, contacts, servers] = await Promise.all([
      call<Me>('me'),
      call<Contact[]>('contacts'),
      call<Server[]>('servers'),
    ]);
    this.me = me;
    this.contacts = contacts;
    this.servers = servers;
    if (v.kind === 'server') {
      const [channels, members] = await Promise.all([
        call<Channel[]>('channels', { server: v.server }),
        call<Member[]>('members', { server: v.server }),
      ]);
      if (this.view.kind === 'server' && this.view.server === v.server) {
        this.channels = channels;
        this.members = members;
        const first = channels.find((c) => c.kind === 'text');
        if (!this.view.channel && first) await this.openChannel(first.id);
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
    delete this.unread[key];
    try {
      const page = await call<Message[]>('messages', { ...args, limit: PAGE });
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

  async send(text: string, replyTo?: string) {
    const args = this.#chatArgs();
    if (!args) return;
    await call('sendMessage', { ...args, text, replyTo });
  }

  // ── Voz ─────────────────────────────────────────────────────────────

  async #loadVoice() {
    const voice = await call<VoiceState>('voice');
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
        } else if (!event.message.mine) {
          this.unread[key] = (this.unread[key] ?? 0) + 1;
        }
        if (event.channel === DM_CHANNEL) this.#scheduleRefresh();
        break;
      }
      case 'messageUpdated': {
        if (event.chat !== this.chatId) break;
        const updated = event.message;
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
      case 'joinDenied':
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

export function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export const app = new AppState();
