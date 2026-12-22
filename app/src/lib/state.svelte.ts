// Estado de la interfaz. La verdad está en el nodo; aquí solo se guarda lo
// que se muestra y se refresca cuando el nodo avisa de cambios.

import { t, tError } from './i18n.svelte';
import { onFileEvent } from './files.svelte';
import { stickers } from './stickers.svelte';
import { hasLink } from './links';
import { notices, type Arrival } from './notices.svelte';
import {
  type HiddenServer,
  call,
  onEvent,
  type Channel,
  type ChannelKind,
  type Contact,
  type InboxEntry,
  type Me,
  type LinkItem,
  type Member,
  type Message,
  type NodeEvent,
  type BoardEntry,
  type ScreenInfo,
  type VoiceState,
  type OwnStatus,
  type Player,
  type Server,
  type Task,
  type CalendarEvent,
  type WikiArticle,
  type WikiKind,
} from './api';
import { drafts, type Place } from './drafts.svelte';
import { READY } from './ready';
import type { MentionArg } from './mentions';

export type View =
  | { kind: 'home' }
  | { kind: 'dm'; chat: string }
  | { kind: 'server'; server: string; channel: string | null };

/** Qué se ve en un chat: la conversación o uno de sus artefactos. */
export type Tab = 'chat' | 'board' | 'tasks' | 'calendar' | 'wiki' | 'converter' | 'media';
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
  | 'screen'
  | 'serverSettings'
  | 'hideServer';

/** Secciones de los ajustes de un servidor. */
export type ServerSection =
  | 'general'
  | 'channels'
  | 'members'
  | 'invites'
  | 'host'
  | 'you'
  | 'danger';

/** Secciones de los ajustes del programa. */
export type SettingsSection =
  | 'profile'
  | 'language'
  | 'media'
  | 'notices'
  | 'hidden'
  | 'privacy'
  | 'account'
  | 'security'
  | 'about';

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
  /** Los que he quitado de mi lista. */
  hiddenServers = $state<HiddenServer[]>([]);
  /** El que se está preguntando si quitar, y dónde se vuelve si no. */
  hiding = $state<{ server: Server; back: Dialog } | null>(null);
  channels = $state<Channel[]>([]);
  voice = $state<VoiceState>({ current: null, participants: [] });
  /** Alguien usa una versión más nueva: hay cosas que aquí no se ven. */
  outdated = $state(false);
  /** Quién está hablando ahora mismo, por su id. */
  speaking = $state<Record<string, boolean>>({});
  /** Nivel del micrófono (0 a 1) durante la prueba. */
  micLevel = $state(0);
  /** Nombres del canal de voz en el que estoy y de su servidor. */
  voiceLabel = $state<{ channel: string; server: string; kind: ChannelKind } | null>(null);
  /** Las pantallas del equipo, mientras se elige cuál compartir. */
  screens = $state<ScreenInfo[]>([]);
  members = $state<Member[]>([]);

  view = $state<View>({ kind: 'home' });
  /**
   * Al entrar en un servidor se abre también un canal. En teléfono no: antes se
   * ve la lista, y abrirlo sin verlo lo daría por leído.
   */
  opensChannel = true;
  /** Se está entrando en un canal concreto de un servidor que aún carga. */
  entering = $state(false);
  messages = $state<Message[]>([]);
  messagesLoading = $state(false);
  hasOlder = $state(false);
  /** Sube cada vez que llega un mensaje al chat abierto. */
  arrivals = $state(0);
  /** La conversación abierta dentro de un mensaje del chat, si hay alguna. */
  thread = $state<{
    root: Message;
    messages: Message[];
    loading: boolean;
    /** Si cuelga de una tarea y no de un mensaje, cuál. */
    task?: Task;
    /** O si cuelga de un artículo de la wiki. */
    article?: WikiArticle;
  } | null>(null);
  /** Los artículos de la wiki del canal abierto, sin su texto entero. */
  wiki = $state<WikiArticle[]>([]);
  /** El artículo que se está leyendo, con su texto. */
  wikiOpen = $state<WikiArticle | null>(null);
  /** Las tareas del canal abierto, si tiene lista. */
  tasks = $state<Task[]>([]);
  /** Los eventos del calendario del canal abierto que puedo ver. */
  calendar = $state<CalendarEvent[]>([]);
  /** Sube cada vez que llega un mensaje a la conversación abierta. */
  threadArrivals = $state(0);
  /** Artefactos activados en el chat abierto. */
  artifacts = $state<string[]>([]);
  tab = $state<Tab>('chat');
  /** Adjuntos que hay en el chat abierto, por tipo. */
  mediaCounts = $state<MediaCounts>({ images: 0, videos: 0, files: 0, links: 0 });
  /** Cambia cada vez que llega o se borra un adjunto del chat abierto. */
  mediaVersion = $state(0);
  /** El tablero que está en pantalla, si lo hay, recibe aquí sus avisos. */
  boardListener: ((event: BoardEvent) => void) | null = null;

  /** Contactos y gente de mis servidores que están jugando ahora. */
  players = $state<Player[]>([]);
  /** Fotos de gente que no es contacto ni del servidor abierto: quien está
   * en una sala de voz de otro servidor, por ejemplo. */
  extraAvatars = $state<Record<string, string>>({});

  /** Imágenes descargadas (fotos e iconos), por huella, como `data:` URL. */
  images = $state<Record<string, string>>({});

  /**
   * Mensajes por leer de cada chat (`chat` o `servidor:canal`). El nodo lo
   * guarda; aquí se adelanta al llegar un mensaje para que se vea al momento.
   */
  unread = $state<Record<string, number>>({});
  /** De esos, cuántos me mencionan; se avisan aunque el servidor esté silenciado. */
  pings = $state<Record<string, number>>({});
  /** Lo último de cada conversación directa y de cada canal con pendientes. */
  inbox = $state<InboxEntry[]>([]);
  dialog = $state<Dialog>(null);
  /** Sección con la que se abren los ajustes del servidor. */
  serverSection = $state<ServerSection>('general');
  /** Sección de los ajustes del programa que se abre o está abierta. */
  settingsSection = $state<SettingsSection>('profile');
  /** En teléfono: abrir Ajustes por la lista de secciones y no por una. */
  settingsList = false;
  toast = $state<{
    text: string;
    kind: 'ok' | 'error';
    action?: { label: string; run: () => void };
  } | null>(null);

  #lastChannel: Record<string, string> = {};
  #lastTab: Record<string, Tab> = {};
  #refreshTimer: ReturnType<typeof setTimeout> | undefined;
  #inboxTimer: ReturnType<typeof setTimeout> | undefined;
  #toastTimer: ReturnType<typeof setTimeout> | undefined;
  #loadingImages = new Set<string>();

  /** Huella de la foto de cada usuario conocido. */
  avatars = $derived.by(() => {
    const map: Record<string, string> = { ...this.extraAvatars };
    for (const p of this.players) if (p.avatar) map[p.id] = p.avatar;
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

  /** Dónde se escribe en el chat abierto, o en la conversación que cuelga de `thread`. */
  place(thread: string | null = null): Place | null {
    const v = this.view;
    if (v.kind === 'dm') return { chat: v.chat, channel: null, thread };
    if (v.kind === 'server' && v.channel) return { chat: v.server, channel: v.channel, thread };
    return null;
  }

  /** Si algo se ha borrado, sus borradores también. */
  #syncDrafts() {
    drafts.sync().catch(() => {});
  }

  serverUnread(server: string): number {
    // De un servidor silenciado solo se avisa de las menciones.
    const counts = this.servers.find((s) => s.id === server)?.muted ? this.pings : this.unread;
    let total = 0;
    for (const [key, n] of Object.entries(counts)) {
      if (key.startsWith(`${server}:`)) total += n;
    }
    return total;
  }

  /** Si estoy en algún servidor, aunque lo haya quitado de mi lista. */
  get hasServers(): boolean {
    return this.servers.length + this.hiddenServers.length > 0;
  }

  get dmUnread(): number {
    return this.contacts.reduce((sum, c) => sum + (this.unread[c.chat] ?? 0), 0);
  }

  async init() {
    try {
      drafts.onfail = (e) =>
        this.notify(
          t('No se está guardando lo que escribes: {reason}', { reason: message(e) }),
          'error',
        );
      this.me = await call<Me>('me');
      await Promise.all([this.refresh(), drafts.load(this.me.id)]);
      await this.#loadVoice();
      this.outdated = await call<boolean>('outdated');
      onEvent((e) => this.#handle(e));
      notices.start({
        open: () => this.chatKey,
        thread: () => this.thread?.root.id ?? null,
        quiet: () => this.me?.status === 'dnd',
        title: (a) => this.#noticeTitle(a),
        go: (chat, channel, thread) => {
          const going = channel ? this.openServerChannel(chat, channel) : this.openDm(chat);
          going
            .then(() => (thread ? this.openThreadOf(chat, thread) : undefined))
            .catch((e) => this.notify(message(e), 'error'));
        },
      });
      this.ready = true;
    } catch (e) {
      this.fatal = message(e);
    }
  }

  async refresh() {
    const v = this.view;
    const [me, contacts, servers, notes, players, hidden] = await Promise.all([
      call<Me>('me'),
      call<Contact[]>('contacts'),
      call<Server[]>('servers'),
      this.notesChat ?? call<string>('notes'),
      call<Player[]>('playingNow'),
      READY.hideServers ? call<HiddenServer[]>('hiddenServers') : [],
      this.#loadInbox(),
    ]);
    this.me = me;
    this.players = players;
    this.notesChat = notes;
    this.contacts = contacts;
    this.#warnClashes(servers);
    this.servers = servers;
    this.hiddenServers = hidden;
    this.#syncDrafts();
    this.#watchSilences();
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
        this.#watchSilences();
        const first = channels.find((c) => c.kind === 'text');
        // Sin canal abierto, o con uno que se acaba de eliminar, se abre el primero.
        const open = this.view.channel;
        if (!open || !channels.some((c) => c.id === open)) {
          if (first && this.opensChannel) await this.openChannel(first.id);
          // El que se estaba leyendo ya no está: se vuelve a la lista.
          else if (open) this.leaveChannel();
        }
      }
    }
    this.#syncImages();
  }

  /** Avisa cuando mi @ pasa a estar repetido en un servidor. */
  #warnClashes(servers: Server[]) {
    if (!this.ready) return;
    for (const server of servers) {
      const before = this.servers.find((s) => s.id === server.id);
      if (server.handleClash && before && !before.handleClash) {
        this.notify(
          t('En «{name}» ya hay alguien con tu @. Allí se te ve como @{handle}.', {
            name: server.name,
            handle: server.handle,
          }),
        );
      }
    }
  }

  #silenceTimer: ReturnType<typeof setTimeout> | undefined;

  /** Vuelve a mirar cuando acabe el silencio que antes termine. */
  #watchSilences() {
    clearTimeout(this.#silenceTimer);
    const ends = [...this.servers, ...this.members]
      .map((s) => s.silencedUntil)
      .filter((until): until is number => until !== null);
    if (ends.length === 0) return;
    const wait = Math.min(Math.max(Math.min(...ends) - Date.now(), 0) + 500, 2 ** 31 - 1);
    this.#silenceTimer = setTimeout(() => {
      this.refresh().catch((e) => this.notify(message(e), 'error'));
    }, wait);
  }

  /** Trae del nodo lo pendiente y lo último de cada conversación. */
  async #loadInbox() {
    const inbox = await call<InboxEntry[]>('inbox');
    const unread: Record<string, number> = {};
    for (const entry of inbox) {
      const key = entry.channel ? `${entry.chat}:${entry.channel}` : entry.chat;
      // Lo que está abierto ya se está leyendo.
      if (entry.unread > 0 && key !== this.chatKey) unread[key] = entry.unread;
    }
    const pings: Record<string, number> = {};
    for (const entry of inbox) {
      const key = entry.channel ? `${entry.chat}:${entry.channel}` : entry.chat;
      if (entry.mentions > 0 && key !== this.chatKey) pings[key] = entry.mentions;
    }
    this.inbox = inbox;
    this.unread = unread;
    this.pings = pings;
  }

  #scheduleInbox() {
    clearTimeout(this.#inboxTimer);
    this.#inboxTimer = setTimeout(() => {
      this.#loadInbox().catch((e) => this.notify(message(e), 'error'));
    }, 80);
  }

  /** Deja dicho en el nodo que el chat abierto está leído hasta ahora. */
  #markRead() {
    const args = this.#chatArgs();
    if (!args) return;
    const fresh = this.contact?.isNew;
    call('markRead', args)
      .then(() => (fresh ? this.refresh() : undefined))
      .catch(() => {});
  }

  /** Descarga las imágenes en uso y suelta las que ya nadie usa. */
  #syncImages() {
    const used = new Set<string>(Object.values(this.avatars));
    for (const s of [...this.servers, ...this.hiddenServers]) if (s.icon) used.add(s.icon);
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

  /** Pregunta si quitar un servidor de mi lista. `back`, lo que vuelve si no. */
  askHide(server: Server, back: Dialog = null) {
    this.hiding = { server, back };
    this.dialog = 'hideServer';
  }

  /** Lo quita de mi lista: sigo dentro, pero aquí no sale ni avisa. */
  async hideServer(server: Server) {
    const open = this.view.kind === 'server' && this.view.server === server.id ? this.view : null;
    // Se sale por el camino de siempre, que suelta el micrófono y la cámara.
    if (this.voice.current?.server === server.id) await this.leaveVoice();
    await call('setServerHidden', { server: server.id, on: true });
    if (open && this.view.kind === 'server' && this.view.server === server.id) this.openHome();
    for (const counts of [this.unread, this.pings]) {
      for (const key of Object.keys(counts)) if (key.startsWith(`${server.id}:`)) delete counts[key];
    }
    // El núcleo tira lo que tenía a medias allí: se aparta por si se deshace.
    const kept = drafts.of(server.id);
    await this.refresh();
    this.notify(t('«{name}» ya no está en tu lista', { name: server.name }), 'ok', {
      label: t('Deshacer'),
      run: () => {
        this.showServer(server.id)
          .then(() => drafts.restore(kept))
          // Se vuelve a donde se estaba, si no se ha ido ya a otra parte.
          .then(() => (open && this.view.kind === 'home' ? this.openServer(server.id) : undefined))
          .catch((e) => this.notify(message(e), 'error'));
      },
    });
  }

  /** Devuelve a mi lista un servidor quitado. */
  async showServer(server: string) {
    await call('setServerHidden', { server, on: false });
    await this.refresh();
  }

  openHome() {
    this.view = { kind: 'home' };
    this.messages = [];
    this.thread = null;
  }

  async openDm(chat: string) {
    this.view = { kind: 'dm', chat };
    await this.#loadMessages();
  }

  /** Del canal a la lista de canales, sin salir del servidor. */
  leaveChannel() {
    if (this.view.kind !== 'server') return;
    this.view = { kind: 'server', server: this.view.server, channel: null };
    this.messages = [];
    this.thread = null;
  }

  async openServer(server: string, enter = this.opensChannel) {
    if (this.view.kind === 'server' && this.view.server === server) return;
    this.entering = enter;
    this.view = { kind: 'server', server, channel: null };
    this.channels = [];
    this.members = [];
    this.messages = [];
    this.thread = null;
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
      if (target && enter) await this.openChannel(target.id);
    } catch (e) {
      this.notify(message(e), 'error');
    } finally {
      // Si mientras cargaba se ha ido a otro servidor, manda ese.
      if (this.view.kind !== 'server' || this.view.server === server) this.entering = false;
    }
  }

  async openChannel(channel: string) {
    if (this.view.kind !== 'server') return;
    this.view = { kind: 'server', server: this.view.server, channel };
    this.#lastChannel[this.view.server] = channel;
    await this.#loadMessages();
  }

  /** Abre un canal concreto de un servidor, esté o no abierto ese servidor. */
  async openServerChannel(server: string, channel: string) {
    if (this.view.kind === 'server' && this.view.server === server) {
      if (this.channels.some((c) => c.id === channel)) await this.openChannel(channel);
      return;
    }
    this.#lastChannel[server] = channel;
    await this.openServer(server, true);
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
    this.thread = null;
    this.hasOlder = false;
    this.messagesLoading = true;
    this.artifacts = [];
    this.tasks = [];
    this.calendar = [];
    this.wiki = [];
    this.wikiOpen = null;
    this.tab = 'chat';
    this.mediaCounts = { images: 0, videos: 0, files: 0, links: 0 };
    delete this.unread[key];
    this.#markRead();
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
    if (artifacts.includes('tasks')) await this.loadTasks();
    if (artifacts.includes('calendar')) await this.loadCalendar();
    if (artifacts.includes('wiki')) await this.loadWiki();
  }

  // ── Wiki ────────────────────────────────────────────────────────────

  /** Abre la wiki del canal, activándola antes si no lo estaba. */
  async openWiki() {
    const args = this.#chatArgs();
    if (!args) return;
    if (!this.artifacts.includes('wiki')) {
      await call('addWiki', args);
      await this.#loadArtifacts();
    }
    if (this.artifacts.includes('wiki')) this.setTab('wiki');
  }

  /** Abre el conversor de archivos, activándolo antes si no lo estaba. */
  async openConverter() {
    const args = this.#chatArgs();
    if (!args) return;
    if (!this.artifacts.includes('converter')) {
      await call('addConverter', args);
      await this.#loadArtifacts();
    }
    if (this.artifacts.includes('converter')) this.setTab('converter');
  }

  async loadWiki() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    const list = await call<WikiArticle[]>('wiki', args);
    if (this.chatKey !== key) return;
    this.wiki = list;
    // El artículo abierto sigue al día, o se cierra si lo han quitado.
    const open = this.wikiOpen;
    if (!open) return;
    if (!list.some((w) => w.id === open.id)) {
      this.wikiOpen = null;
      if (this.thread?.article) this.thread = null;
      return;
    }
    const fresh = await call<WikiArticle>('wikiArticle', { chat: args.chat, id: open.id });
    if (this.chatKey !== key || this.wikiOpen?.id !== fresh.id) return;
    this.wikiOpen = fresh;
    const thread = this.thread;
    if (thread?.article?.id === fresh.id) {
      thread.article = fresh;
      thread.root = wikiRoot(fresh);
      if (document.hasFocus()) this.#markThreadRead();
    }
  }

  /** Los artículos de la wiki que contienen lo buscado. */
  async searchWiki(query: string): Promise<WikiArticle[]> {
    const args = this.#chatArgs();
    if (!args) return [];
    return call<WikiArticle[]>('wiki', { ...args, text: query });
  }

  async openWikiArticle(id: string) {
    const chat = this.chatId;
    if (!chat) return;
    const article = await call<WikiArticle>('wikiArticle', { chat, id });
    if (this.chatId !== chat) return;
    if (this.thread?.article && this.thread.article.id !== id) this.thread = null;
    this.wikiOpen = article;
  }

  closeWikiArticle() {
    this.wikiOpen = null;
    if (this.thread?.article) this.thread = null;
  }

  /** Publica un artículo y lo deja abierto. */
  async addWikiArticle(title: string, text: string, kind: WikiKind = 'article') {
    const args = this.#chatArgs();
    if (!args) return;
    const id = await call<string>('wikiAdd', { ...args, title, text, kind });
    await this.loadWiki();
    await this.openWikiArticle(id);
  }

  async editWikiArticle(id: string, title: string, text: string) {
    if (!this.chatId) return;
    await call('wikiEdit', { chat: this.chatId, id, title, text });
    await this.loadWiki();
  }

  /** Valida un artículo, lo marca como falso o retira lo dicho. */
  async voteWiki(id: string, kind: 'up' | 'down' | 'none') {
    if (!this.chatId) return;
    await call('wikiVote', { chat: this.chatId, id, kind });
    await this.loadWiki();
  }

  async deleteWikiArticle(id: string) {
    if (!this.chatId) return;
    await call('wikiDelete', { chat: this.chatId, id });
    await this.loadWiki();
  }

  /** Abre la conversación que cuelga de un artículo de la wiki. */
  async openWikiThread(article: WikiArticle) {
    const chat = this.chatId;
    if (!chat) return;
    if (this.tab !== 'wiki') this.setTab('wiki');
    if (this.wikiOpen?.id !== article.id) await this.openWikiArticle(article.id);
    if (this.thread?.article?.id === article.id) return;
    this.thread = { root: wikiRoot(article), messages: [], loading: true, article };
    try {
      const messages = await call<Message[]>('thread', { chat, id: article.id });
      if (this.thread?.article?.id !== article.id) return;
      this.thread.messages = messages;
      this.threadArrivals++;
      this.#markThreadRead();
    } catch (e) {
      if (this.thread?.article?.id === article.id) this.thread = null;
      throw e;
    } finally {
      if (this.thread?.article?.id === article.id) this.thread.loading = false;
    }
  }

  // ── Calendario ──────────────────────────────────────────────────────

  /** Abre el calendario del canal, activándolo antes si no lo estaba. */
  async openCalendar() {
    const args = this.#chatArgs();
    if (!args) return;
    if (!this.artifacts.includes('calendar')) {
      await call('addCalendar', args);
      await this.#loadArtifacts();
    }
    if (this.artifacts.includes('calendar')) this.setTab('calendar');
  }

  async loadCalendar() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    const events = await call<CalendarEvent[]>('calendar', args);
    if (this.chatKey === key) this.calendar = events;
  }

  /** Crea un evento o, con `id`, lo cambia. `members` vacío: para todos. */
  async putCalendarEvent(event: {
    id?: string;
    title: string;
    note: string;
    start: number;
    end: number;
    allDay: boolean;
    color: number;
    members: string[];
  }) {
    const args = this.#chatArgs();
    if (!args) return;
    await call('calendarPut', { ...args, ...event });
    await this.loadCalendar();
  }

  async deleteCalendarEvent(id: string) {
    if (!this.chatId) return;
    await call('calendarDelete', { chat: this.chatId, id });
    await this.loadCalendar();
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
    // La conversación abierta es de la pestaña que se deja.
    if (tab !== this.tab) this.thread = null;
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

  // ── Tareas ──────────────────────────────────────────────────────────

  /** Abre la lista de tareas del canal, activándola antes si no lo estaba. */
  async openTasks() {
    const args = this.#chatArgs();
    if (!args) return;
    if (!this.artifacts.includes('tasks')) {
      await call('addTasks', args);
      await this.#loadArtifacts();
    }
    if (this.artifacts.includes('tasks')) this.setTab('tasks');
  }

  async loadTasks() {
    const key = this.chatKey;
    const args = this.#chatArgs();
    if (!key || !args) return;
    const tasks = await call<Task[]>('tasks', args);
    if (this.chatKey !== key) return;
    this.tasks = tasks;
    // La conversación abierta sigue a su tarea, o se cierra con ella.
    const open = this.thread;
    if (open?.task) {
      const fresh = tasks.find((k) => k.id === open.task!.id);
      if (!fresh) this.thread = null;
      else {
        open.task = fresh;
        open.root = taskRoot(fresh);
        if (document.hasFocus()) this.#markThreadRead();
      }
    }
  }

  async addTask(title: string, note: string, member: string) {
    const args = this.#chatArgs();
    if (!args) return;
    await call('taskAdd', { ...args, title, note, member });
  }

  async editTask(id: string, title: string, note: string, member: string) {
    if (!this.chatId) return;
    await call('taskEdit', { chat: this.chatId, id, title, note, member });
  }

  async setTaskDone(id: string, on: boolean) {
    if (!this.chatId) return;
    await call('taskDone', { chat: this.chatId, id, on });
  }

  async deleteTask(id: string) {
    if (!this.chatId) return;
    await call('taskDelete', { chat: this.chatId, id });
  }

  /** Abre la conversación que cuelga de una tarea del canal abierto. */
  async openTaskThread(task: Task) {
    const chat = this.chatId;
    if (!chat) return;
    if (this.tab !== 'tasks') this.setTab('tasks');
    if (this.thread?.task?.id === task.id) return;
    this.thread = { root: taskRoot(task), messages: [], loading: true, task };
    try {
      const messages = await call<Message[]>('thread', { chat, id: task.id });
      if (this.thread?.task?.id !== task.id) return;
      this.thread.messages = messages;
      this.threadArrivals++;
      this.#markThreadRead();
    } catch (e) {
      if (this.thread?.task?.id === task.id) this.thread = null;
      throw e;
    } finally {
      if (this.thread?.task?.id === task.id) this.thread.loading = false;
    }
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

  async send(text: string, replyTo?: string, mentions: MentionArg[] = [], thread?: string) {
    const args = this.#chatArgs();
    if (!args) return;
    await call('sendMessage', { ...args, text, replyTo, mentions, thread });
  }

  // ── Conversaciones dentro de un mensaje ─────────────────────────────

  /** Abre la conversación que cuelga de un mensaje del chat abierto. */
  async openThread(root: Message) {
    const chat = this.chatId;
    if (!chat || root.threadRoot) return;
    if (this.thread?.root.id === root.id) return;
    this.thread = { root, messages: [], loading: true };
    try {
      const messages = await call<Message[]>('thread', { chat, id: root.id });
      if (this.thread?.root.id !== root.id) return;
      this.thread.messages = messages;
      this.threadArrivals++;
      this.#markThreadRead();
    } catch (e) {
      if (this.thread?.root.id === root.id) this.thread = null;
      throw e;
    } finally {
      if (this.thread?.root.id === root.id) this.thread.loading = false;
    }
  }

  /** Como `openThread`, sabiendo solo de qué mensaje cuelga. */
  async openThreadOf(chat: string, id: string) {
    if (this.chatId !== chat) return;
    const root =
      this.messages.find((m) => m.id === id) ??
      (await call<Message | null>('message', { chat, id }));
    if (this.chatId !== chat) return;
    if (root) return this.openThread(root);
    // No es de un mensaje: será la de una tarea.
    if (!this.tasks.some((k) => k.id === id)) await this.loadTasks();
    const task = this.tasks.find((k) => k.id === id);
    if (task) return this.openTaskThread(task);
    // Ni de una tarea: de un artículo de la wiki.
    const article = this.wiki.find((w) => w.id === id);
    if (article) await this.openWikiThread(article);
  }

  closeThread() {
    this.thread = null;
  }

  #markThreadRead() {
    const open = this.thread;
    if (!open || !this.chatId || !open.root.thread?.unread) return;
    call('markThreadRead', { chat: this.chatId, id: open.root.id }).catch(() => {});
  }

  /** Vuelve a pedir el resumen de las conversaciones de los mensajes a la vista. */
  #reloadThreads() {
    const chat = this.chatId;
    if (!chat) return;
    for (const m of this.messages) {
      if (!m.thread) continue;
      call<Message | null>('message', { chat, id: m.id })
        .then((fresh) => {
          if (!fresh || this.chatId !== chat) return;
          this.messages = this.messages.map((old) => (old.id === fresh.id ? fresh : old));
          if (this.thread?.root.id === fresh.id) this.thread.root = fresh;
        })
        .catch(() => {});
    }
  }

  /** Elige mi @. */
  async setHandle(handle: string) {
    await call('setHandle', { text: handle });
    await this.refresh();
  }

  /** Añade como contacto a alguien de mis servidores y abre su chat. */
  async addPerson(id: string) {
    const chat = await call<string>('addPerson', { id });
    await this.refresh();
    await this.openDm(chat);
  }

  // ── Voz ─────────────────────────────────────────────────────────────

  async #loadVoice() {
    const voice = await call<VoiceState>('voice');
    // La cámara se apagó sola: se dice por qué, una vez.
    const failed = voice.current?.videoError;
    if (failed && failed !== this.voice.current?.videoError) {
      this.notify(t('La cámara se apagó: {reason}', { reason: tError(failed) }), 'error');
    }
    const cut = voice.current?.screenError;
    if (cut && cut !== this.voice.current?.screenError) {
      this.notify(t('Se dejó de compartir la pantalla: {reason}', { reason: tError(cut) }), 'error');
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
    await this.joinVoiceIn(this.view.server, channel.id, channel.name, channel.kind);
  }

  /** Entra en un canal de voz de cualquiera de mis servidores. */
  async joinVoiceIn(server: string, channel: string, name: string, kind: ChannelKind = 'voice') {
    const current = this.voice.current;
    if (current?.server === server && current.channel === channel) return;
    await call('voiceJoin', { server, channel });
    this.voiceLabel = {
      kind,
      channel: name,
      server: this.servers.find((s) => s.id === server)?.name ?? '',
    };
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

  /**
   * Empieza a compartir la pantalla. Con un solo monitor, sin más; con
   * varios, se pregunta cuál.
   */
  async shareScreen() {
    const screens = await call<ScreenInfo[]>('screens');
    if (screens.length > 1) {
      this.screens = screens;
      this.dialog = 'screen';
      return;
    }
    await this.setScreen(true, screens[0]?.name);
  }

  /** Comparte la pantalla `name` (sin nombre, la principal) o deja de compartir. */
  async setScreen(on: boolean, name?: string) {
    await call('screenSet', { on, device: name });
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

  async edit(id: string, text: string, mentions: MentionArg[] = []) {
    if (this.chatId) await call('editMessage', { chat: this.chatId, id, text, mentions });
  }

  async remove(id: string) {
    if (this.chatId) await call('deleteMessage', { chat: this.chatId, id });
  }

  /** Envía una encuesta al chat abierto. */
  async sendPoll(question: string, options: string[], multiple: boolean) {
    const args = this.#chatArgs();
    if (!args) return;
    await call('sendPoll', { ...args, text: question, options, multiple });
  }

  /** Vota en una encuesta las opciones dadas por su posición; ninguna quita el voto. */
  async votePoll(id: string, choices: number[]) {
    if (this.chatId) await call('votePoll', { chat: this.chatId, id, choices });
  }

  async closePoll(id: string) {
    if (this.chatId) await call('closePoll', { chat: this.chatId, id });
  }

  /** Pone la reacción si no la tenía, o la quita si ya era mía. */
  async toggleReaction(msg: Message, emoji: string) {
    if (!this.chatId) return;
    const mine = msg.reactions.some((r) => r.emoji === emoji && r.mine);
    await call('react', { chat: this.chatId, id: msg.id, emoji, on: !mine });
  }

  notify(text: string, kind: 'ok' | 'error' = 'ok', action?: { label: string; run: () => void }) {
    this.toast = { text, kind, action };
    this.holdToast(false);
  }

  /** Con el ratón o el foco encima, el aviso espera. */
  holdToast(on: boolean) {
    clearTimeout(this.#toastTimer);
    if (on || !this.toast) return;
    const { kind, action } = this.toast;
    const wait = action ? 8000 : kind === 'error' ? 6000 : 2500;
    this.#toastTimer = setTimeout(() => (this.toast = null), wait);
  }

  /** Quién escribe y dónde, para el título de un aviso del sistema. */
  #noticeTitle(a: Arrival): string {
    const name = a.message.authorName;
    if (!a.channel) return name;
    const server = this.servers.find((s) => s.id === a.chat)?.name ?? '';
    const channel =
      (this.view.kind === 'server' && this.view.server === a.chat
        ? this.channels.find((c) => c.id === a.channel)?.name
        : undefined) ??
      this.inbox.find((e) => e.chat === a.chat && e.channel === a.channel)?.channelName;
    return channel
      ? t('{name} en #{channel} · {server}', { name, channel, server })
      : t('{name} · {server}', { name, server });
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
        if (event.message.threadRoot) {
          this.#threadMessage(event.chat, event.channel, key, event.message);
          break;
        }
        if (key === this.chatKey) {
          this.#insert(event.message);
          if (!event.message.mine) this.#markRead();
          if (event.message.file || hasLink(event.message.text)) {
            this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
          }
        } else if (!event.message.mine) {
          this.unread[key] = (this.unread[key] ?? 0) + 1;
        }
        // De un servidor solo se avisa de todo si así se eligió para él; de
        // las menciones se avisa cuando llegan, un momento después.
        if (event.channel === DM_CHANNEL) {
          notices.push({ chat: event.chat, message: event.message, mention: false });
        } else if (this.servers.find((s) => s.id === event.chat)?.notifyAll) {
          notices.push({
            chat: event.chat,
            channel: event.channel,
            message: event.message,
            mention: false,
          });
        }
        // Las conversaciones se ordenan por su último mensaje.
        if (event.channel === DM_CHANNEL) this.#scheduleRefresh();
        else this.#scheduleInbox();
        break;
      }
      case 'messageUpdated': {
        this.#scheduleInbox();
        if (event.chat !== this.chatId) break;
        const updated = event.message;
        // Pudo cambiar de enlaces, o llegar su vista previa.
        if (hasLink(updated.text) || this.mediaCounts.links > 0) {
          this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
        }
        const refresh = (m: Message) => {
          if (m.id === updated.id) return updated;
          // Las citas de este mensaje muestran el texto nuevo.
          if (m.replyTo?.id === updated.id) {
            return { ...m, replyTo: { ...m.replyTo, text: updated.text.slice(0, 140) } };
          }
          return m;
        };
        this.messages = this.messages.map(refresh);
        if (this.thread) {
          if (this.thread.root.id === updated.id) {
            this.thread.root = updated;
            // Llegó algo mientras la tenía delante: ya está visto.
            if (document.hasFocus()) this.#markThreadRead();
          }
          this.thread.messages = this.thread.messages.map(refresh);
        }
        break;
      }
      case 'messageDeleted':
        this.#scheduleInbox();
        this.#syncDrafts();
        if (event.chat !== this.chatId) break;
        if (this.hasMedia) this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
        {
          const known = this.messages.some((m) => m.id === event.id);
          const without = (list: Message[]) =>
            list
              .filter((m) => m.id !== event.id)
              .map((m) =>
                m.replyTo?.id === event.id
                  ? { ...m, replyTo: { ...m.replyTo, text: '', authorName: '', missing: true } }
                  : m,
              );
          this.messages = without(this.messages);
          if (this.thread?.root.id === event.id) this.thread = null;
          else if (this.thread) this.thread.messages = without(this.thread.messages);
          // Si no estaba en el chat, era de dentro de una conversación:
          // cambia la cuenta del mensaje del que colgaba.
          if (!known) this.#reloadThreads();
        }
        break;
      case 'profile':
        this.messages = this.messages.map((m) =>
          m.author === event.peer ? { ...m, authorName: event.name } : m,
        );
        if (this.thread) {
          this.thread.messages = this.thread.messages.map((m) =>
            m.author === event.peer ? { ...m, authorName: event.name } : m,
          );
        }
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
      case 'mentioned': {
        const key =
          event.channel === DM_CHANNEL ? event.chat : `${event.chat}:${event.channel}`;
        const root = event.message.threadRoot ?? undefined;
        if (key !== this.chatKey || (root && this.thread?.root.id !== root)) {
          this.notify(t('{name} te ha mencionado', { name: event.message.authorName }));
        }
        notices.push({
          chat: event.chat,
          channel: event.channel === DM_CHANNEL ? undefined : event.channel,
          message: event.message,
          mention: true,
          thread: root,
        });
        this.#scheduleInbox();
        break;
      }
      case 'handleAssigned':
        this.notify(
          t('En «{name}» ahora eres @{handle}', { name: event.name, handle: event.handle }),
        );
        this.#scheduleRefresh();
        break;
      case 'expelled':
        this.notify(t('Te han expulsado de «{name}»', { name: event.name }));
        this.#scheduleRefresh();
        break;
      case 'serverDeleted':
        this.notify(t('«{name}» se ha eliminado', { name: event.name }));
        this.#scheduleRefresh();
        break;
      case 'artifacts':
        if (this.#isOpen(event.chat, event.channel)) {
          this.#loadArtifacts().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'tasks':
        if (this.#isOpen(event.chat, event.channel)) {
          this.loadTasks().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'tasksGone':
        this.#syncDrafts();
        if (event.chat === this.chatId && this.artifacts.includes('tasks')) {
          this.loadTasks().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'wiki':
        if (this.#isOpen(event.chat, event.channel)) {
          this.loadWiki().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'wikiGone':
        this.#syncDrafts();
        if (event.chat === this.chatId && this.artifacts.includes('wiki')) {
          this.loadWiki().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'calendar':
        if (event.chat === this.chatId && this.artifacts.includes('calendar')) {
          this.loadCalendar().catch((e) => this.notify(message(e), 'error'));
        }
        break;
      case 'calendarInvited':
        this.notify(
          t('{name} te ha incluido en un evento: {title}', { name: event.by, title: event.title }),
        );
        break;
      case 'taskAssigned':
        this.notify(
          t('{name} te ha asignado una tarea: {title}', { name: event.by, title: event.title }),
        );
        break;
      case 'taskCompleted':
        this.notify(
          t('{name} ha completado «{title}»', { name: event.by, title: event.title }),
        );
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

  /** Llega un mensaje de dentro de una conversación: no va al chat. */
  #threadMessage(chat: string, channel: string, key: string, msg: Message) {
    const root = msg.threadRoot!;
    const open = this.thread;
    if (open && open.root.id === root && chat === this.chatId) {
      if (!open.messages.some((m) => m.id === msg.id)) {
        let i = open.messages.length;
        while (i > 0 && open.messages[i - 1].ts > msg.ts) i--;
        open.messages.splice(i, 0, msg);
        this.threadArrivals++;
      }
    }
    if (msg.file && key === this.chatKey) {
      this.#loadMedia().catch((e) => this.notify(message(e), 'error'));
    }
    if (msg.mine) return;
    // Con el chat delante no queda como pendiente; su conversación, sí.
    if (key === this.chatKey) this.#markRead();
    // Solo me toca si el mensaje de arriba es mío o ya escribí ahí; en una
    // conversación directa, siempre.
    const dm = channel === DM_CHANNEL;
    if (dm || msg.thread?.involved) {
      if (key !== this.chatKey) this.unread[key] = (this.unread[key] ?? 0) + 1;
      notices.push({
        chat,
        channel: dm ? undefined : channel,
        message: msg,
        mention: false,
        thread: root,
      });
    }
    this.#scheduleInbox();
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

/** Una tarea hecha pasar por el mensaje del que cuelga su conversación. */
function taskRoot(task: Task): Message {
  return {
    id: task.id,
    author: task.assignee,
    authorName: task.assigneeName,
    ts: task.created,
    text: task.title,
    mine: false,
    edited: false,
    replyTo: null,
    reactions: [],
    file: null,
    sticker: null,
    links: [],
    poll: null,
    mentions: [],
    mentionsMe: false,
    threadRoot: null,
    thread: task.thread,
  };
}

/** Un artículo hecho pasar por el mensaje del que cuelga su conversación. */
function wikiRoot(article: WikiArticle): Message {
  return {
    id: article.id,
    author: article.author,
    authorName: article.authorName,
    ts: article.created,
    text: article.title,
    mine: article.mine,
    edited: false,
    replyTo: null,
    reactions: [],
    file: null,
    sticker: null,
    links: [],
    poll: null,
    mentions: [],
    mentionsMe: false,
    threadRoot: null,
    thread: article.thread,
  };
}

/** El texto de un error, en el idioma elegido. */
export function message(e: unknown): string {
  return tError(e instanceof Error ? e.message : String(e));
}

export const app = new AppState();
