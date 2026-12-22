<script lang="ts">
  import { tablet } from '../lib/tablet.svelte';
  import { drafts, placeKey, type Place } from '../lib/drafts.svelte';
  import { READY } from '../lib/ready';
  import { fit } from '../lib/fit';
  import { spell } from '../lib/spell.svelte';
  import { dateFormat, t, tn } from '../lib/i18n.svelte';
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { call, inTauri, openLink, type FileInfo, type Message } from '../lib/api';
  import { parts, plain, scan, suggest, typing, type Mentionable } from '../lib/mentions';
  import { entries, shape } from '../lib/album';
  import * as files from '../lib/files.svelte';
  import { app, message as errorText, SEARCH_PAGE, type Tab } from '../lib/state.svelte';
  import { voiceNote } from '../lib/voiceNote.svelte';
  import {
    avatarColor,
    copy,
    excerpt,
    formatDay,
    formatTime,
    sameDay,
    statusLabel,
    playingLabel,
  } from '../lib/format';
  import Album from './Album.svelte';
  import Attachment from './Attachment.svelte';
  import Sticker from './Sticker.svelte';
  import Poll from './Poll.svelte';
  import PollDialog from './PollDialog.svelte';
  import Tasks from './Tasks.svelte';
  import Calendar from './Calendar.svelte';
  import Wiki from './Wiki.svelte';
  import StickerCard from './StickerCard.svelte';
  import Avatar from './Avatar.svelte';
  import Board from './Board.svelte';
  import ComposerMenu, { type ComposerOption } from './ComposerMenu.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';
  import LinkCard from './LinkCard.svelte';
  import Media from './Media.svelte';
  import MediaViewer from './MediaViewer.svelte';
  import MessageMenu from './MessageMenu.svelte';
  import Picker from './Picker.svelte';
  import Modal from './Modal.svelte';
  import Rich from './Rich.svelte';
  import VoiceRecorder from './VoiceRecorder.svelte';
  import Self from './Chat.svelte';

  /** Es el panel de la conversación de un mensaje, no el chat entero. */
  let { thread = false }: { thread?: boolean } = $props();
  /** Los mensajes que se enseñan: los del chat o los de la conversación. */
  const list = $derived(thread ? (app.thread?.messages ?? []) : app.messages);
  /** El mensaje del que cuelga lo que se escribe aquí, si es una conversación. */
  const root = $derived(thread ? app.thread?.root : undefined);

  /** Mensajes seguidos del mismo autor se agrupan si distan menos de esto. */
  const GROUP_MS = 5 * 60_000;

  let scroller = $state<HTMLElement>();
  let input = $state<HTMLTextAreaElement>();
  let draft = $state('');
  let loadingOlder = $state(false);
  /** Tardan: encima de los mensajes sale la silueta de los que vienen. */
  let olderLate = $state(false);
  /** Si la vista está pegada al final, los mensajes nuevos la arrastran. */
  let pinned = true;

  let replyingTo = $state<Message | null>(null);
  let editing = $state<Message | null>(null);
  let deleting = $state<Message | null>(null);
  /** Lo más que puede ocupar aquí un archivo: lo decide el dueño del servidor. */
  const fileLimit = $derived(app.server?.fileLimit ?? files.DEFAULT_FILE_LIMIT);
  const ATTACH = $derived<ComposerOption[]>([
    { id: 'image', icon: 'image', label: t('Imagen'), hint: t('Fotos y capturas') },
    { id: 'video', icon: 'video', label: t('Vídeo'), hint: t('Clips y grabaciones') },
    {
      id: 'file',
      icon: 'file',
      label: t('Archivo'),
      hint: t('Cualquier archivo, hasta {max}', { max: files.formatSize(fileLimit) }),
    },
    // Dentro de una conversación no hay encuestas.
    ...(thread
      ? []
      : [{ id: 'poll', icon: 'poll', label: t('Encuesta'), hint: t('Una pregunta con opciones para votar') }]),
  ]);
  /** Se está creando una encuesta. */
  let polling = $state(false);
  const ACCEPT: Record<string, string> = {
    image: 'image/jpeg,image/png,image/webp,image/gif',
    video: 'video/mp4,video/webm,video/ogg',
    file: '',
  };

  let picker = $state<HTMLInputElement>();
  /** Archivos elegidos, a la espera de enviarse. */
  let staged = $state.raw<files.Staged[]>([]);
  /** Cuántos archivos se pueden preparar a la vez. */
  const MAX_STAGED = 10;
  let staging = $state(false);
  /** Envío en curso: fracción entregada y cómo cancelarlo. */
  let upload = $state<{ fraction: number; abort: AbortController; item: files.Staged } | null>(
    null,
  );
  let viewing = $state<FileInfo | null>(null);
  /** Imágenes y vídeos del chat ya descargados, para pasar de uno a otro. */
  const media = $derived(
    list.flatMap((m) =>
      m.file && m.file.kind !== 'file' && (m.file.ready || files.transfers[m.file.id]?.state === 'ready')
        ? [m.file]
        : [],
    ),
  );
  /** Hay un archivo arrastrándose sobre el chat. */
  let dragging = $state(0);
  /** Pestañas del chat: la conversación y un artefacto por cada uno activado. */
  const TAB_NAMES: Record<string, { label: () => string; icon: string }> = {
    board: { label: () => t('Tablero'), icon: 'board' },
    tasks: { label: () => t('Tareas'), icon: 'tasks' },
    calendar: { label: () => t('Calendario'), icon: 'calendar' },
    wiki: { label: () => t('Wiki'), icon: 'wiki' },
    converter: { label: () => t('Conversor'), icon: 'convert' },
  };
  /** Tareas mías sin hacer en este canal. */
  const myTasks = $derived(app.tasks.filter((k) => k.mine && !k.done).length);
  const tabs = $derived(app.artifacts.filter((kind) => kind in TAB_NAMES) as Tab[]);
  const ARTIFACTS = $derived<ComposerOption[]>([
    {
      id: 'board',
      icon: 'board',
      label: t('Tablero'),
      hint: app.artifacts.includes('board')
        ? t('Abrir el tablero de este chat')
        : t('Un lienzo infinito para dibujar entre todos'),
    },
    // Las tareas son de los servidores, y la lista la abre su dueño.
    ...(app.server && (app.server.isOwner || app.artifacts.includes('tasks'))
      ? [
          {
            id: 'tasks',
            icon: 'tasks',
            label: t('Tareas'),
            hint: app.artifacts.includes('tasks')
              ? t('Abrir la lista de tareas de este canal')
              : t('Reparte tareas entre los miembros'),
          },
        ]
      : []),
    // El calendario también es de los servidores y lo lleva su dueño.
    ...(app.server && (app.server.isOwner || app.artifacts.includes('calendar'))
      ? [
          {
            id: 'calendar',
            icon: 'calendar',
            label: t('Calendario'),
            hint: app.artifacts.includes('calendar')
              ? t('Abrir el calendario de este canal')
              : t('Eventos con fecha, para todos o para quien elijas'),
          },
        ]
      : []),
    // La wiki la activa el dueño; después escribe en ella cualquiera.
    ...(app.server && (app.server.isOwner || app.artifacts.includes('wiki'))
      ? [
          {
            id: 'wiki',
            icon: 'wiki',
            label: t('Wiki'),
            hint: app.artifacts.includes('wiki')
              ? t('Abrir la wiki de este canal')
              : t('Artículos que escriben y validan entre todos'),
          },
        ]
      : []),
    // El conversor también vale en un mensaje directo, para cualquiera.
    ...(READY.converter && (!app.server || app.server.isOwner || app.artifacts.includes('converter'))
      ? [
          {
            id: 'converter',
            icon: 'convert',
            label: t('Conversor'),
            hint: app.artifacts.includes('converter')
              ? t('Abrir el conversor de archivos')
              : t('Pasa imágenes, PDF y Word a otros formatos, sin subirlos'),
          },
        ]
      : []),
  ]);

  /** En teléfono, el botón de adjuntar ofrece también los artefactos. */
  const plus = $derived(tablet.phone && !thread);

  function openArtifact(kind: string) {
    if (kind === 'calendar') app.openCalendar().catch((e) => app.notify(errorText(e), 'error'));
    if (kind === 'board') app.openBoard().catch((e) => app.notify(errorText(e), 'error'));
    if (kind === 'wiki') app.openWiki().catch((e) => app.notify(errorText(e), 'error'));
    if (kind === 'converter') app.openConverter().catch((e) => app.notify(errorText(e), 'error'));
    if (kind === 'tasks') app.openTasks().catch((e) => app.notify(errorText(e), 'error'));
  }

  // Al volver a la conversación se retoma por donde iba.
  $effect(() => {
    if (app.tab === 'chat' && pinned) void tick().then(toBottom);
    // Oculto no se puede medir lo que ocupa el texto.
    if (app.tab === 'chat' && !silenced) void tick().then(resize);
  });

  let extras = $state<'attach' | 'artifacts' | null>(null);
  let attachBtn = $state<HTMLButtonElement>();
  let artifactsBtn = $state<HTMLButtonElement>();

  let menu = $state<{ msg: Message; x: number; y: number; emojiOnly: boolean } | null>(null);
  /** Panel de emojis, stickers y GIFs del cuadro de escribir. */
  let picking = $state<{ x: number; y: number } | null>(null);
  /** Ancho de la zona de mensajes: sin sitio, la conversación la ocupa entera. */
  let wrapWidth = $state(0);
  let tasksWidth = $state(0);
  /** Panel de emojis para reaccionar a un mensaje. */
  let reacting = $state<{ msg: Message; x: number; y: number } | null>(null);
  /** Mensaje resaltado un momento tras saltar a él desde una cita. */
  let flashed = $state<string | null>(null);

  // ── Buscador ────────────────────────────────────────────────────────

  let searchOpen = $state(false);
  let searchInput = $state<HTMLInputElement>();
  let searchBox = $state<HTMLElement>();
  let query = $state('');
  /** Lo que se buscó para obtener `results`; vacío si aún no se ha buscado. */
  let searched = $state('');
  let results = $state<Message[]>([]);
  let searchBusy = $state(false);
  let searchMore = $state(false);
  let searchError = $state('');
  let searchRun = 0;
  /** Resultado marcado, el que abre Enter. */
  let active = $state(0);
  let resultsBox = $state<HTMLElement>();

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === 'Escape') return closeSearch();
    if (e.key === 'Enter') {
      e.preventDefault();
      const hit = results[active];
      if (hit) choose(hit);
      return;
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    if (results.length === 0) return;
    const next = active + (e.key === 'ArrowDown' ? 1 : -1);
    active = Math.max(0, Math.min(results.length - 1, next));
    void tick().then(() =>
      resultsBox?.querySelector('.hit.active')?.scrollIntoView({ block: 'nearest' }),
    );
  }

  /** Va al mensaje encontrado y deja el chat a la vista. */
  function choose(hit: Message) {
    searchOpen = false;
    void jumpTo(hit.id);
  }

  async function openSearch() {
    searchOpen = true;
    await tick();
    searchInput?.focus();
    searchInput?.select();
  }

  function closeSearch() {
    searchOpen = false;
    if (!tablet.on) input?.focus();
  }

  async function runSearch(more = false) {
    const text = query.trim();
    const run = ++searchRun;
    if (!text) {
      results = [];
      active = 0;
      searched = '';
      searchBusy = searchMore = false;
      searchError = '';
      return;
    }
    searchBusy = true;
    try {
      const before = more ? results[results.length - 1]?.ts : undefined;
      const page = await app.search(text, before);
      if (run !== searchRun) return;
      results = more ? [...results, ...page] : page;
      if (!more) active = 0;
      searchMore = page.length === SEARCH_PAGE;
      searched = text;
      searchError = '';
    } catch (e) {
      if (run !== searchRun) return;
      searchError = errorText(e);
    } finally {
      if (run === searchRun) searchBusy = false;
    }
  }

  // Busca al dejar de escribir un momento.
  $effect(() => {
    void query;
    const timer = setTimeout(() => void runSearch(), 180);
    return () => clearTimeout(timer);
  });

  function onWindowKey(e: KeyboardEvent) {
    if (thread || app.tab !== 'chat') return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      void openSearch();
    }
  }

  function onWindowPointer(e: PointerEvent) {
    if (searchOpen && searchBox && !searchBox.contains(e.target as Node)) searchOpen = false;
  }

  const title = $derived(
    app.isNotes ? t('Notas privadas') : (app.contact?.name ?? app.channel?.name ?? ''),
  );
  const placeholder = $derived(
    thread
      ? t('Escribe en la conversación')
      : app.isNotes
      ? t('Escribe una nota')
      : app.view.kind === 'dm'
        ? t('Escribe a {name}', { name: title })
        : t('Escribe en #{name}', { name: title }),
  );

  /** A quién se puede mencionar en este chat. */
  const people = $derived.by<Mentionable[]>(() => {
    if (app.view.kind === 'server') {
      return app.members.map((m) => ({ id: m.id, handle: m.handle, name: m.name }));
    }
    const other = app.contact;
    const me = app.me;
    if (app.isNotes || !other || !me) return [];
    return [
      { id: other.id, handle: other.handle, name: other.name },
      { id: me.id, handle: me.handle, name: me.name },
    ];
  });
  /** Mencionar a todos es cosa de quien modera el servidor. */
  const pingsAll = $derived(!!app.server && (app.server.isOwner || app.server.isAdmin));

  /** La mención que se está escribiendo, si el cursor está en una. */
  let mentioning = $state<{ start: number; query: string } | null>(null);
  let mentionIndex = $state(0);
  const mentionOptions = $derived.by(() => {
    if (!mentioning) return [];
    const list = suggest(
      people.filter((p) => p.id !== app.me?.id),
      mentioning.query,
    ).map((p) => ({ key: p.id, handle: p.handle, name: p.name, id: p.id as string | null }));
    const all = t('todos');
    if (pingsAll && all.startsWith(mentioning.query)) {
      list.push({ key: 'all', handle: all, name: t('Avisa a todo el canal'), id: null });
    }
    return list;
  });

  function trackMention() {
    const el = input;
    const next =
      el && el.selectionStart === el.selectionEnd ? typing(draft, el.selectionStart) : null;
    if (next?.start !== mentioning?.start || next?.query !== mentioning?.query) mentionIndex = 0;
    mentioning = next;
  }

  async function pickMention(handle: string) {
    const m = mentioning;
    if (!m || !input) return;
    const rest = draft.slice(input.selectionStart);
    mentioning = null;
    await setDraft(`${draft.slice(0, m.start)}@${handle} ${rest.replace(/^ /, '')}`);
    const end = m.start + handle.length + 2;
    input.focus();
    input.setSelectionRange(end, end);
    trackCaret();
  }

  /** Puedo quitar ese mensaje de otro: modero el servidor y no es del dueño. */
  function moderates(msg: Message): boolean {
    const server = app.server;
    if (!server || msg.mine) return false;
    return server.isOwner || (server.isAdmin && msg.author !== server.owner);
  }

  /** Me han silenciado en este servidor: leo, pero no escribo. */
  const silenced = $derived(app.server?.silenced ?? false);
  const silencedNote = $derived.by(() => {
    const until = app.server?.silencedUntil;
    if (!until) return t('Te han silenciado en este servidor. Puedes leer, pero no escribir.');
    const date = dateFormat({
      day: 'numeric',
      month: 'short',
      hour: '2-digit',
      minute: '2-digit',
    }).format(until);
    return t('Te han silenciado en este servidor hasta el {date}. Puedes leer, pero no escribir.', {
      date,
    });
  });

  // ── Borrador ────────────────────────────────────────────────────────
  // Cada conversación guarda lo suyo (ver `drafts.svelte.ts`): aquí se lleva
  // y se trae al cambiar de una a otra.

  const place = $derived(thread && !root ? null : app.place(root?.id ?? null));
  const key = $derived(place && placeKey(place));
  /** Dónde es lo que hay ahora en el cuadro. */
  let here: Place | null = null;
  let hereKey: string | null = null;
  let caret = 0;
  /** El mensaje al que se respondía, mientras se recupera. */
  let lostReply: string | null = null;
  /** Lo que había en el cuadro antes de ponerse a editar un mensaje. */
  let aside: { text: string; caret: number; reply: Message | null } | null = null;

  function trackCaret() {
    if (!input || editing) return;
    caret = input.selectionStart ?? caret;
    if (here) drafts.move(here, caret);
  }

  /** Busca un mensaje citado: pudo quedar lejos, o ya no existir. */
  async function findReply(id: string) {
    const at = hereKey;
    if (!here) return;
    const found = await call<Message | null>('message', { chat: here.chat, id }).catch(() => undefined);
    // Sin respuesta no se sabe: se deja como estaba.
    if (hereKey !== at || found === undefined) return;
    if (lostReply === id) {
      lostReply = null;
      if (editing && aside) aside.reply ??= found;
      else replyingTo ??= found;
      keep();
    } else if (!found && replyingTo?.id === id) replyingTo = null;
  }

  function keep() {
    if (!here || editing) return;
    const reply = replyingTo;
    drafts.put(here, { text: draft, replyTo: reply?.id ?? lostReply, reply, files: staged }, caret);
  }

  /** Devuelve al cuadro lo que había antes de editar. */
  function putBack() {
    const was = aside;
    aside = null;
    editing = null;
    replyingTo = was?.reply ?? null;
    caret = was?.caret ?? 0;
    return setDraft(was?.text ?? '', caret);
  }

  function stopUpload() {
    if (!upload) return;
    upload.abort.abort();
    app.notify(t('El envío se ha parado. Los archivos que faltan siguen preparados en su conversación.'));
  }

  onDestroy(() => {
    keep();
    here = hereKey = null;
    stopUpload();
    drafts.flush();
  });

  // Al cambiar de chat: recuperar lo suyo, ir al final y enfocar el cuadro.
  $effect(() => {
    void key;
    // Sin `untrack`, empezar un envío contaría como cambiar de chat.
    untrack(() => {
      // Lo último tecleado puede no haberse apuntado aún.
      keep();
      stopUpload();
      drafts.flush();
      here = place;
      hereKey = key;
      const saved = here && drafts.get(here);
      draft = saved?.text ?? '';
      caret = saved?.caret ?? 0;
      staged = saved?.files ?? [];
      replyingTo = saved?.reply ?? null;
      lostReply = replyingTo ? null : (saved?.replyTo ?? null);
      if (lostReply) void findReply(lostReply);
    });
    pinned = true;
    aside = null;
    editing = null;
    menu = null;
    picking = null;
    reacting = null;
    viewing = null;
    dragging = 0;
    searchOpen = false;
    query = '';
    void tick().then(() => {
      resize();
      // En tableta saldría el teclado y taparía media pantalla sin pedirlo.
      if (tablet.on) return;
      input?.focus();
      input?.setSelectionRange(caret, caret);
      // Un texto largo se enseña por donde se iba.
      if (input && caret === draft.length) input.scrollTop = input.scrollHeight;
    });
  });

  // Va después del anterior: así nunca guarda lo de un chat en otro.
  $effect(() => {
    void [draft, replyingTo, staged, editing];
    untrack(keep);
  });

  /** El último mensaje llegado con el chat delante: entra con suavidad. */
  let fresh = $state<string | null>(null);
  let before: { chat: unknown; id: string; ts: number } | null = null;
  $effect.pre(() => {
    const chat = thread ? app.thread?.root.id : app.chatKey;
    const last = list.at(-1);
    // Lo que viene al abrir el chat no cuenta como recién llegado.
    const arrived =
      !!last && !!before && before.chat === chat && before.id !== last.id && last.ts >= before.ts;
    const id = arrived ? last.id : before?.chat === chat && before?.id === last?.id ? undefined : null;
    before = last ? { chat, id: last.id, ts: last.ts } : null;
    if (id !== undefined) fresh = id;
  });

  // Al llegar mensajes: seguir abajo solo si ya estábamos abajo.
  $effect(() => {
    void (thread ? app.threadArrivals : app.arrivals);
    if (pinned) void tick().then(toBottom);
  });

  // Al cerrar la conversación se vuelve a escribir en el chat.
  let hadThread = false;
  $effect(() => {
    const open = !!app.thread;
    if (!thread && hadThread && !open && !tablet.on) input?.focus();
    hadThread = open;
  });

  function openThread(msg: Message) {
    app.openThread(msg).catch((e) => app.notify(errorText(e), 'error'));
  }

  // Si eliminan el mensaje al que respondía o que editaba, se cancela.
  $effect(() => {
    if (thread ? app.thread?.loading : app.messagesLoading) return;
    const ids = new Set(list.map((m) => m.id));
    // El citado puede ser de antes de lo cargado.
    const reply = replyingTo?.id;
    if (reply && !ids.has(reply)) untrack(() => void findReply(reply));
    if (editing && !ids.has(editing.id)) cancelCompose();
  });

  function toBottom() {
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  function onScroll() {
    if (!scroller) return;
    pinned = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
  }

  async function loadOlder() {
    if (!scroller || loadingOlder) return;
    loadingOlder = true;
    let height = scroller.scrollHeight;
    // Mantiene a la vista el mensaje que se estaba leyendo.
    const hold = async () => {
      await tick();
      if (!scroller) return;
      scroller.scrollTop += scroller.scrollHeight - height;
      height = scroller.scrollHeight;
    };
    const late = setTimeout(() => {
      olderLate = true;
      void hold();
    }, 150);
    await app.loadOlder();
    clearTimeout(late);
    olderLate = false;
    await hold();
    loadingOlder = false;
  }

  async function setDraft(text: string, at = text.length) {
    draft = text;
    caret = at;
    await tick();
    resize();
    input?.focus();
    input?.setSelectionRange(at, at);
  }

  /** Escribe `text` donde está el cursor, sin perder lo ya escrito. */
  async function insertText(text: string) {
    if (!input || input.disabled) return;
    const [from, to] = [input.selectionStart ?? draft.length, input.selectionEnd ?? draft.length];
    if (draft.length - (to - from) + text.length > 4000) return;
    draft = draft.slice(0, from) + text + draft.slice(to);
    await tick();
    resize();
    input.setSelectionRange(from + text.length, from + text.length);
    trackCaret();
  }

  /** Sticker del chat que se ha tocado, para enseñar su pack. */
  let stickerInfo = $state<{ msg: Message; x: number; y: number } | null>(null);

  function sendSticker(pack: string, sticker: string) {
    return sendPicked('sendSticker', { pack, id: sticker });
  }

  /** Envía algo elegido en el panel (un sticker o un GIF) y lo cierra. */
  async function sendPicked(cmd: 'sendSticker' | 'sendGif', what: Record<string, string>) {
    const target = app.target;
    if (!target || editing) return;
    const reply = replyingTo;
    const at = hereKey;
    replyingTo = null;
    picking = null;
    pinned = true;
    try {
      await call(cmd, { ...target, ...what, replyTo: reply?.id, thread: root?.id });
    } catch (e) {
      if (hereKey === at) replyingTo ??= reply;
      app.notify(errorText(e), 'error');
    }
    input?.focus();
  }

  function togglePicker(e: MouseEvent) {
    if (picking) {
      picking = null;
      return;
    }
    // En teléfono el panel ocupa el sitio del teclado.
    if (tablet.phone) input?.blur();
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    picking = { x: rect.left - 8, y: rect.top - 12 };
  }

  // ── Adjuntos ────────────────────────────────────────────────────────

  function pickFile(kind: string) {
    if (kind === 'poll') {
      polling = true;
      return;
    }
    if (!picker) return;
    picker.accept = ACCEPT[kind] ?? '';
    picker.value = '';
    picker.click();
  }

  /** Añade archivos a los que ya están preparados para enviar. */
  async function attach(list: Iterable<File> | null | undefined) {
    const incoming = Array.from(list ?? []);
    if (incoming.length === 0 || upload || staging || (!thread && app.tab !== 'chat')) return;
    if (editing) {
      app.notify(t('Termina de editar antes de adjuntar un archivo.'), 'error');
      return;
    }
    if (app.server && !app.server.canSendFiles) {
      app.notify(t('En este servidor solo el dueño y los administradores envían archivos.'), 'error');
      return;
    }
    staging = true;
    const at = hereKey;
    try {
      for (const file of incoming) {
        if (staged.length >= MAX_STAGED) {
          app.notify(t('Se pueden preparar hasta {max} archivos a la vez.', { max: MAX_STAGED }), 'error');
          break;
        }
        const problem = files.rejection(file, fileLimit);
        if (problem) {
          app.notify(incoming.length > 1 ? `${file.name}: ${problem}` : problem, 'error');
          continue;
        }
        const item = await files.stage(file);
        // Se ha cambiado de conversación mientras se preparaba.
        if (hereKey !== at) break;
        staged = [...staged, item];
      }
    } finally {
      staging = false;
    }
    if (!tablet.on) input?.focus();
  }

  function onPaste(e: ClipboardEvent) {
    const pasted = Array.from(e.clipboardData?.files ?? []);
    if (pasted.length === 0) return;
    e.preventDefault();
    void attach(pasted);
  }

  /**
   * Si lo que se arrastra son archivos de fuera. La ventana de la app en
   * Linux no siempre lo anuncia como `Files` mientras se arrastra: a veces
   * solo da la lista de direcciones.
   */
  function hasFiles(e: DragEvent): boolean {
    const types = Array.from(e.dataTransfer?.types ?? []);
    return (
      types.includes('Files') ||
      types.includes('application/x-moz-file') ||
      (types.includes('text/uri-list') && !types.includes('text/html'))
    );
  }

  /** Archivos soltados sobre la ventana de la app, que los entrega como rutas. */
  async function onNativeDrop(paths: string[]) {
    if (app.tab !== 'chat' || paths.length === 0) return;
    if (upload || staging) return;
    if (editing) {
      app.notify(t('Termina de editar antes de adjuntar un archivo.'), 'error');
      return;
    }
    if (app.server && !app.server.canSendFiles) {
      app.notify(t('En este servidor solo el dueño y los administradores envían archivos.'), 'error');
      return;
    }
    staging = true;
    const read: File[] = [];
    try {
      for (const path of paths.slice(0, MAX_STAGED)) {
        try {
          read.push(await files.fromDroppedPath(path));
        } catch (e) {
          app.notify(errorText(e), 'error');
        }
      }
    } finally {
      staging = false;
    }
    await attach(read);
  }

  // En la app, quien ve los archivos arrastrados es la ventana, no la página.
  onMount(() => {
    // Lo que se suelta sobre la ventana va al chat, no a la conversación.
    if (!inTauri || thread) return;
    let stop: (() => void) | undefined;
    let gone = false;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        const drag = event.payload;
        if (drag.type === 'enter' || drag.type === 'over') {
          dragging = app.tab === 'chat' ? 1 : 0;
        } else {
          dragging = 0;
          if (drag.type === 'drop') void onNativeDrop(drag.paths);
        }
      })
      .then((unlisten) => {
        if (gone) unlisten();
        else stop = unlisten;
      });
    return () => {
      gone = true;
      stop?.();
    };
  });

  /** El arrastre terminó o salió de la ventana: fuera el aviso de soltar. */
  function onDragGone(e: DragEvent) {
    const outside =
      e.type !== 'dragleave' ||
      (e.relatedTarget === null &&
        (e.clientX <= 0 || e.clientY <= 0 || e.clientX >= innerWidth || e.clientY >= innerHeight));
    if (outside) dragging = 0;
  }

  /** Lo que se arrastra sobre la conversación no es cosa del chat de debajo. */
  function own(e: DragEvent): boolean {
    if (!hasFiles(e)) return false;
    if (thread) e.stopPropagation();
    return true;
  }

  function onDrop(e: DragEvent) {
    const dropped = e.dataTransfer?.files;
    if (!dropped?.length && !hasFiles(e)) return;
    e.preventDefault();
    if (thread) e.stopPropagation();
    dragging = 0;
    if (!dropped?.length) {
      app.notify(t('No se pudo leer lo que soltaste. Prueba con el botón de adjuntar.'), 'error');
      return;
    }
    void attach(dropped);
  }

  // ── Mensajes de audio ───────────────────────────────────────────────
  // La grabación la lleva `voiceNote.svelte.ts`; aquí, su sitio en la barra.

  const recording = $derived(key !== null && voiceNote.key === key);
  /** Por qué no se puede grabar aquí ahora, o `null` si se puede. */
  const recordBlock = $derived(
    app.server && !app.server.canSendFiles
      ? t('En este servidor solo el dueño y los administradores envían archivos.')
      : app.voice.current
        ? t('Sal de la llamada para grabar un audio.')
        : null,
  );

  /** Vuelve el cuadro de texto, con lo que tenía. */
  async function backToText() {
    await tick();
    resize();
    // Si ya se está en otra cosa, el foco no se le quita.
    if (document.activeElement === document.body && !tablet.on) input?.focus();
  }

  async function record() {
    if (recordBlock) return app.notify(recordBlock, 'error');
    if (!place || upload || staging) return;
    try {
      await voiceNote.start(place);
    } catch (e) {
      app.notify(errorText(e), 'error');
      void backToText();
    }
  }

  function cancelAudio() {
    voiceNote.cancel();
    void backToText();
  }

  async function sendAudio() {
    if (voiceNote.phase !== 'recording') return;
    const at = hereKey;
    const reply = editing ? null : replyingTo;
    if (reply) replyingTo = null;
    pinned = true;
    await voiceNote.send(reply, fileLimit);
    if (hereKey === at) void backToText();
  }

  // Un audio que se cortó, o que no salió, queda con los archivos preparados.
  onMount(() =>
    voiceNote.onstash((at, item) => {
      if (at !== hereKey) return;
      if (!staged.includes(item)) staged = [...staged, item];
      const reply = (here && drafts.get(here)?.reply) ?? null;
      if (!editing) replyingTo ??= reply;
      else if (aside) aside.reply ??= reply;
      void backToText();
    }),
  );

  /** Envía los archivos preparados, uno por mensaje; el texto va con el primero. */
  async function sendFiles() {
    const target = app.target;
    const queue = [...staged];
    if (!target || queue.length === 0 || upload) return;
    const text = draft.trim();
    const reply = replyingTo;
    const from = here;
    const at = hereKey;
    const abort = new AbortController();
    try {
      for (const [i, item] of queue.entries()) {
        upload = { fraction: 0, abort, item };
        await files.send(
          target,
          item,
          i === 0 ? text : '',
          i === 0 ? reply?.id : undefined,
          (f) => upload && (upload.fraction = f),
          abort.signal,
          root?.id,
        );
        if (hereKey !== at) {
          // Llegó a salir justo al cambiar de conversación: allí ya no falta.
          const left = from && drafts.get(from);
          if (left) {
            const rest = { ...left, files: left.files.filter((s) => s !== item) };
            if (i === 0) Object.assign(rest, { text: '', replyTo: null, reply: null });
            drafts.put(from, rest, 0);
          }
          break;
        }
        pinned = true;
        staged = staged.filter((s) => s !== item);
        if (i === 0) {
          replyingTo = null;
          await setDraft('');
        }
      }
    } catch (e) {
      if (!abort.signal.aborted) app.notify(errorText(e), 'error');
    } finally {
      upload = null;
    }
  }

  async function send() {
    if (staged.length > 0) return sendFiles();
    const text = draft.trim();
    if (!text) return;
    const edit = editing;
    const reply = replyingTo;
    const from = here;
    const at = hereKey;
    // Se vacía antes de enviar para no borrar lo que se escriba mientras tanto.
    if (edit) void putBack();
    else {
      replyingTo = null;
      void setDraft('');
    }
    try {
      const mentions = scan(text, people, pingsAll);
      if (edit) {
        if (text !== plain(edit, people)) await app.edit(edit.id, text, mentions);
      } else {
        pinned = true;
        await app.send(text, reply?.id, mentions, root?.id);
      }
    } catch (e) {
      if (edit) {
        if (hereKey === at && !editing) beginEdit(edit, text);
      } else if (hereKey === at && !editing) {
        replyingTo ??= reply;
        // Si ya se estaba escribiendo otra cosa, va detrás.
        await setDraft(draft ? `${text}\n${draft}` : text);
      } else if (hereKey === at && aside) {
        aside.text = aside.text ? `${text}\n${aside.text}` : text;
        aside.reply ??= reply;
      } else if (from) {
        const now = drafts.get(from);
        const back = now?.text ? `${text}\n${now.text}` : text;
        const quoted = now?.replyTo ? now : { replyTo: reply?.id ?? null, reply };
        drafts.put(
          from,
          { text: back, replyTo: quoted.replyTo, reply: quoted.reply, files: now?.files ?? [] },
          back.length,
        );
      }
      app.notify(errorText(e), 'error');
    }
  }

  function onKey(e: KeyboardEvent) {
    if (mentioning && mentionOptions.length > 0 && !e.isComposing) {
      const n = mentionOptions.length;
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        mentionIndex = (mentionIndex + (e.key === 'ArrowDown' ? 1 : n - 1)) % n;
        return;
      }
      if ((e.key === 'Enter' || e.key === 'Tab') && !e.shiftKey) {
        e.preventDefault();
        void pickMention(mentionOptions[Math.min(mentionIndex, n - 1)].handle);
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        mentioning = null;
        return;
      }
    }
    // El teclado de un teléfono no tiene Mayús+Intro: ahí Intro baja de línea.
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && !tablet.phone) {
      e.preventDefault();
      void send();
    } else if (e.key === 'Escape' && (editing || replyingTo)) {
      e.preventDefault();
      cancelCompose();
    } else if (e.key === 'Escape' && staged.length > 0 && !upload) {
      // Esc quita el último archivo preparado.
      e.preventDefault();
      staged = staged.slice(0, -1);
    } else if (e.key === 'Escape' && thread) {
      e.preventDefault();
      app.closeThread();
    }
  }

  function resize() {
    if (!input) return;
    input.style.height = 'auto';
    input.style.height = `${Math.min(input.scrollHeight, 200)}px`;
  }

  // ── Acciones sobre un mensaje ───────────────────────────────────────

  function startReply(msg: Message) {
    if (editing) void putBack();
    lostReply = null;
    replyingTo = msg;
    input?.focus();
  }

  function startEdit(msg: Message) {
    beginEdit(msg, plain(msg, people));
  }

  function beginEdit(msg: Message, text: string) {
    // Lo que se estaba escribiendo espera a que se termine de editar.
    if (!editing) aside = { text: draft, caret, reply: replyingTo };
    replyingTo = null;
    editing = msg;
    void setDraft(text);
  }

  function cancelCompose() {
    if (editing) return void putBack();
    replyingTo = null;
    lostReply = null;
    input?.focus();
  }

  async function copyText(msg: Message) {
    if (await copy(msg.text)) app.notify(t('Mensaje copiado'));
    else app.notify(t('No se pudo copiar el mensaje'), 'error');
  }

  function react(msg: Message, emoji: string) {
    app.toggleReaction(msg, emoji).catch((e) => app.notify(errorText(e), 'error'));
  }

  async function confirmDelete() {
    const msg = deleting;
    deleting = null;
    if (!msg) return;
    try {
      await app.remove(msg.id);
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  function openMenu(e: MouseEvent, msg: Message) {
    e.preventDefault();
    menu = { msg, x: e.clientX, y: e.clientY, emojiOnly: false };
  }

  /** Abre el menú pegado al botón que lo pide. */
  function openMenuAt(e: MouseEvent, msg: Message, emojiOnly: boolean) {
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = { msg, x: rect.left, y: rect.bottom + 4, emojiOnly };
  }

  async function jumpTo(id: string) {
    let target = document.getElementById(`msg-${id}`);
    if (!target) {
      // Una conversación está entera a la vista: si no está, es que no existe.
      if (thread) return;
      // Es anterior a lo cargado: se trae el historial desde ese mensaje.
      try {
        await app.showMessage(id);
      } catch (e) {
        app.notify(errorText(e), 'error');
        return;
      }
      await tick();
      target = document.getElementById(`msg-${id}`);
      if (!target) return;
      target.scrollIntoView({ block: 'center' });
    } else {
      target.scrollIntoView({ block: 'center', behavior: 'smooth' });
    }
    flashed = id;
    setTimeout(() => {
      if (flashed === id) flashed = null;
    }, 1600);
  }
</script>

<svelte:window
  onkeydown={onWindowKey}
  onpointerdown={onWindowPointer}
  ondragleave={onDragGone}
  ondragend={onDragGone}
  ondrop={onDragGone}
/>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  class="chat"
  class:inner={thread}
  ondragenter={(e) => own(e) && dragging++}
  ondragleave={(e) => own(e) && (dragging = Math.max(0, dragging - 1))}
  ondragover={(e) => own(e) && e.preventDefault()}
  ondrop={onDrop}
>
  {#if thread && root}
    <header class="thread-head">
      <Icon name="thread" size={18} />
      <h1>{t('Conversación')}</h1>
      {#if list.length > 0}
        <span class="hint">{tn(list.length, '{n} mensaje', '{n} mensajes')}</span>
      {/if}
      <span class="grow"></span>
      <button
        class="icon-btn"
        onclick={() => app.closeThread()}
        title={t('Cerrar (Esc)')}
        aria-label={t('Cerrar conversación')}
      >
        <Icon name="x" size={18} />
      </button>
    </header>
    {#if app.thread?.task}
      {@const task = app.thread.task}
      <div class="root">
        <span class="root-task" class:done={task.done}>
          <Icon name={task.done ? 'check' : 'tasks'} size={16} />
        </span>
        <div class="root-body">
          <span class="root-who">
            <strong>{t('Tarea')}</strong>
            <span>
              {task.mine ? t('Para ti') : t('Para {name}', { name: task.assigneeName })}
            </span>
          </span>
          <p class="root-text">{task.title}</p>
        </div>
      </div>
    {:else if app.thread?.article}
      {@const article = app.thread.article}
      <div class="root">
        <span class="root-task">
          <Icon name="wiki" size={16} />
        </span>
        <div class="root-body">
          <span class="root-who">
            <strong>{t('Artículo')}</strong>
            <span>
              {article.mine ? t('Escrito por ti') : t('De {name}', { name: article.authorName })}
            </span>
          </span>
          <p class="root-text">{article.title}</p>
        </div>
      </div>
    {:else}
    <div class="root">
      <Avatar id={root.author} name={root.authorName} size={28} />
      <div class="root-body">
        <span class="root-who">
          <strong>{root.mine ? t('Tú') : root.authorName}</strong>
          <time>{formatDay(root.ts)} · {formatTime(root.ts)}</time>
        </span>
        <p class="root-text">
          {root.text || (root.sticker ? t('Sticker') : (root.file?.name ?? ''))}
        </p>
      </div>
    </div>
    {/if}
  {:else}
  <header use:fit={4} class:finding={searchOpen && app.tab === 'chat'}>
    {#if app.view.kind === 'dm' && app.contact}
      <Avatar id={app.contact.id} name={app.contact.name} size={28} status={app.contact.status} />
      <h1 style:--chars={app.contact.name.length}>{app.contact.name}</h1>
      <span class="hint">
        {statusLabel(app.contact.status)}{app.contact.activity
          ? ` · ${playingLabel(app.contact.activity)}`
          : app.contact.statusText
            ? ` · ${app.contact.statusText}`
            : ''}
      </span>
    {:else if app.isNotes}
      <span class="hash"><Icon name="notes" size={20} /></span>
      <h1 style:--chars={title.length}>{title}</h1>
      <span class="hint">{t('Solo las ves tú')}</span>
    {:else}
      <span class="hash"><Icon name="hash" size={20} /></span>
      <h1 style:--chars={title.length} {title}>{title}</h1>
    {/if}
    {#if tabs.length > 0 || app.hasMedia}
      <div class="tabs" role="tablist" aria-label={t('Vistas de este chat')}>
        <button
          role="tab"
          aria-selected={app.tab === 'chat'}
          title={t('Chat')}
          onclick={() => app.setTab('chat')}
        >
          <Icon name="message" size={16} /> <span class="tab-name">{t('Chat')}</span>
        </button>
        {#each tabs as kind (kind)}
          <button
            role="tab"
            aria-selected={app.tab === kind}
            title={TAB_NAMES[kind].label()}
            onclick={() => app.setTab(kind)}
          >
            <Icon name={TAB_NAMES[kind].icon} size={16} />
            <span class="tab-name">{TAB_NAMES[kind].label()}</span>
            {#if kind === 'tasks' && myTasks > 0}<span class="tab-count">{myTasks}</span>{/if}
          </button>
        {/each}
        {#if app.hasMedia}
          <button
            role="tab"
            aria-selected={app.tab === 'media'}
            title={t('Multimedia')}
            onclick={() => app.setTab('media')}
          >
            <Icon name="image" size={16} /> <span class="tab-name">{t('Multimedia')}</span>
          </button>
        {/if}
      </div>
    {/if}
    <span class="grow"></span>
    <div class="search" class:gone={app.tab !== 'chat'} bind:this={searchBox}>
      {#if searchOpen}
        <div class="find">
          <Icon name="search" size={16} />
          <input
            bind:this={searchInput}
            bind:value={query}
            placeholder={t('Buscar en este chat')}
            aria-label={t('Buscar en este chat')}
            spellcheck="false"
            onkeydown={onSearchKey}
          />
          {#if searchBusy}<span class="spinner small"></span>{/if}
          <button class="icon-btn small" onclick={closeSearch} title={t('Cerrar')} aria-label={t('Cerrar búsqueda')}>
            <Icon name="x" size={16} />
          </button>
        </div>
        {#if query.trim()}
        <div class="results" role="listbox" aria-label={t('Resultados')} bind:this={resultsBox}>
          {#if searchError}
            <p class="note error">{searchError}</p>
          {:else if !searched}
            <p class="note">{t('Buscando…')}</p>
          {:else if results.length === 0}
            <p class="note">{t('Sin resultados para «{query}».', { query: searched })}</p>
          {:else}
            {#each results as hit, i (hit.id)}
              <button
                class="hit"
                class:active={i === active}
                role="option"
                aria-selected={i === active}
                tabindex="-1"
                onpointermove={() => (active = i)}
                onclick={() => choose(hit)}
              >
                <span class="hit-top">
                  <span class="hit-who" style:color={hit.mine ? undefined : avatarColor(hit.author)}>
                    {hit.mine ? t('Tú') : hit.authorName}
                  </span>
                  <span class="hint">{formatDay(hit.ts)} · {formatTime(hit.ts)}</span>
                </span>
                <span class="hit-text">
                  {#if !hit.text && hit.file}<Icon name="paperclip" size={14} />{/if}
                  {#each excerpt(hit.text || (hit.file?.name ?? ''), searched) as part}
                    {#if part.hit}<mark>{part.text}</mark>{:else}{part.text}{/if}
                  {/each}
                </span>
              </button>
            {/each}
            {#if searchMore}
              <button class="btn quiet more" onclick={() => runSearch(true)} disabled={searchBusy}>
                {searchBusy ? t('Cargando…') : t('Más resultados')}
              </button>
            {/if}
          {/if}
        </div>
        {/if}
      {:else}
        <button class="icon-btn" onclick={openSearch} title={t('Buscar en este chat (Ctrl+F)')} aria-label={t('Buscar en este chat')}>
          <Icon name="search" />
        </button>
      {/if}
    </div>
  </header>
  {/if}

  {#if thread}
    <!-- La conversación no tiene pestañas. -->
  {:else if app.tab === 'board'}
    {#key app.chatKey}
      <Board />
    {/key}
  {:else if app.tab === 'tasks'}
    <div
      class="scroll-wrap"
      class:narrow={tasksWidth > 0 && tasksWidth <= 560}
      bind:clientWidth={tasksWidth}
    >
      {#key app.chatKey}
        <Tasks />
      {/key}
      {#if app.thread?.task}
        <aside class="thread-panel" aria-label={t('Conversación')}>
          <Self thread />
        </aside>
      {/if}
    </div>
  {:else if app.tab === 'wiki'}
    <div
      class="scroll-wrap"
      class:narrow={tasksWidth > 0 && tasksWidth <= 560}
      bind:clientWidth={tasksWidth}
    >
      {#key app.chatKey}
        <Wiki />
      {/key}
      {#if app.thread?.article}
        <aside class="thread-panel" aria-label={t('Conversación')}>
          <Self thread />
        </aside>
      {/if}
    </div>
  {:else if app.tab === 'calendar'}
    {#key app.chatKey}
      <Calendar />
    {/key}
  {:else if app.tab === 'converter'}
    <!-- Se carga al abrirlo: quien no lo usa no lo descarga. -->
    {#await import('./Converter.svelte')}
      <Skeleton shape="drop" />
    {:then { default: Converter }}
      {#key app.chatKey}
        <Converter limit={fileLimit} />
      {/key}
    {:catch}
      <div class="late">
        <p>{t('No se pudo abrir el conversor. Comprueba la conexión y recarga la página.')}</p>
      </div>
    {/await}
  {/if}
  {#if !thread && app.tab === 'media'}
    {#key app.chatKey}
      <Media
        onjump={async (id) => {
          app.setTab('chat');
          await tick();
          await jumpTo(id);
        }}
      />
    {/key}
  {/if}
  <!-- La conversación sigue montada bajo el artefacto para no perder el
       borrador ni por dónde se iba leyendo. -->
  <div class="pane" class:gone={!thread && app.tab !== 'chat'}>
  <div class="scroll-wrap" class:narrow={wrapWidth > 0 && wrapWidth <= 560} bind:clientWidth={wrapWidth}>
  <div class="scroller" class:still={loadingOlder} bind:this={scroller} onscroll={onScroll}>
    {#if thread ? app.thread?.loading : app.messagesLoading}
      <Skeleton shape="messages" />
    {:else if list.length === 0}
      <div class="state">
        {#if thread}
          <p class="hint">{t('Aún no hay respuestas. Escribe la primera.')}</p>
        {:else if app.isNotes}
          <h2>{t('Tus notas privadas')}</h2>
          <p class="hint">
            {t(
              'Un chat contigo mismo para apuntes, enlaces y archivos. Se guarda cifrado en este equipo y no se envía a nadie.',
            )}
          </p>
        {:else if app.view.kind === 'dm'}
          <h2>{t('Aquí empieza tu conversación con {name}', { name: title })}</h2>
          <p class="hint">
            {#if app.contact?.online}
              {t('Los mensajes viajan directamente entre vuestros equipos.')}
            {:else}
              {t(
                '{name} no está en línea. Lo que escribas se guardará aquí y le llegará cuando coincidáis conectados.',
                { name: title },
              )}
            {/if}
          </p>
        {:else}
          <h2>{t('Este es el principio de #{name}', { name: title })}</h2>
          <p class="hint">{t('Aún no hay mensajes. Escribe el primero.')}</p>
        {/if}
      </div>
    {:else}
      <div class="messages">
        {#if !thread && app.hasOlder}
          <button class="btn quiet older" onclick={loadOlder} disabled={loadingOlder}>
            {loadingOlder ? t('Cargando…') : t('Cargar mensajes anteriores')}
          </button>
          {#if olderLate}<Skeleton shape="older" quiet />{/if}
        {/if}
        {#each entries(list) as { msgs, prev } (msgs[0]!.id)}
          {@const msg = msgs[0]!}
          {@const newDay = !prev || !sameDay(prev.ts, msg.ts)}
          {@const head = newDay || prev.author !== msg.author || msg.ts - prev.ts > GROUP_MS}
          {#if newDay}
            <div class="day"><span>{formatDay(msg.ts)}</span></div>
          {/if}
          {#if msgs.length > 1}
          <article
            class="msg"
            class:head
            class:mine={msg.mine}
          >
            {#if !msg.mine}
              <span class="gutter">
                {#if head}<Avatar id={msg.author} name={msg.authorName} size={32} />{/if}
              </span>
            {/if}
            <div class="stack">
              {#if head && !msg.mine && app.view.kind === 'server'}
                <span class="author" style:color={avatarColor(msg.author)}>{msg.authorName}</span>
              {/if}
              <div class="bubble photo">
                <Album
                  {msgs}
                  inThread={thread}
                  {flashed}
                  {fresh}
                  active={menu?.msg.id ?? null}
                  onview={(f) => (viewing = f)}
                  onmenu={openMenu}
                  onmenuat={openMenuAt}
                  onreply={startReply}
                  onreact={react}
                  onthread={openThread}
                />
                <div class="line">
                  <span class="meta"><time>{formatTime(msgs.at(-1)!.ts)}</time></span>
                </div>
              </div>
            </div>
            <!-- El sitio del botón de conversación, para no perder la alineación. -->
            <span class="spare"></span>
          </article>
          {:else}
          {@const photo =
            !msg.sticker && msg.file && msg.file.kind !== 'file' ? shape(msg.file) : null}
          <article
            id="msg-{msg.id}"
            class="msg"
            class:head
            class:mine={msg.mine}
            class:pinged={msg.mentionsMe}
            class:fresh={fresh === msg.id}
            class:flash={flashed === msg.id}
            class:active={menu?.msg.id === msg.id || editing?.id === msg.id}
          >
            {#if !msg.mine}
              <span class="gutter">
                {#if head}<Avatar id={msg.author} name={msg.authorName} size={32} />{/if}
              </span>
            {/if}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="stack" oncontextmenu={(e) => openMenu(e, msg)}>
              {#if head && !msg.mine && app.view.kind === 'server'}
                <span class="author" style:color={avatarColor(msg.author)}>{msg.authorName}</span>
              {/if}
              <div
                class="bubble"
                class:bare={!!msg.sticker}
                class:photo
                class:split={photo?.narrow && (!!msg.text || !!msg.replyTo || msg.links.length > 0)}
                style:--r={photo?.ratio}
                style:--own={photo?.own ? `${photo.own}px` : undefined}
              >
                {#if msg.replyTo}
                  {@const quote = msg.replyTo}
                  <button
                    class="quote"
                    disabled={quote.missing}
                    onclick={() => jumpTo(quote.id)}
                    title={quote.missing ? undefined : t('Ir al mensaje')}
                  >
                    {#if quote.missing}
                      <span class="quote-text">{t('Mensaje eliminado')}</span>
                    {:else}
                      <span class="quote-author">{quote.authorName}</span>
                      <span class="quote-text">{quote.text === 'Sticker' ? t('Sticker') : quote.text}</span>
                    {/if}
                  </button>
                {/if}
                {#if msg.sticker && msg.file}
                  <button
                    class="sticker"
                    onclick={(e) => (stickerInfo = { msg, x: e.clientX, y: e.clientY })}
                    title={t('Sticker de «{name}»', { name: msg.sticker.packName })}
                    aria-label={t('Sticker del pack {name}', { name: msg.sticker.packName })}
                    aria-haspopup="dialog"
                  >
                    <Sticker id={msg.file.id} ready={msg.file.ready} />
                  </button>
                {:else if msg.file}
                  {#snippet stamp()}
                    <span class="meta">{#if msg.edited}{t('editado')} ·{/if} <time>{formatTime(msg.ts)}</time></span>
                  {/snippet}
                  <Attachment
                    file={msg.file}
                    quiet={photo?.narrow}
                    onview={(f) => (viewing = f)}
                    stamp={msg.text ? undefined : stamp}
                  />
                {/if}
                {#if msg.poll}<Poll {msg} poll={msg.poll} />{/if}
                <div class="line" class:alone={!msg.text}>
                  <span class="text"
                    >{#each msg.poll ? [] : parts(msg, people) as piece, i (i)}{#if piece.url}<a
                          href={piece.url}
                          onclick={(e) => {
                            e.preventDefault();
                            openLink(piece.url!);
                          }}>{piece.text}</a
                        >{:else if piece.mention}<span class="mention" class:me={piece.mention.me}
                          >{piece.text}</span
                        >{:else}{piece.text}{/if}{/each}</span
                  >
                  <span class="meta">
                    {#if msg.edited}{t('editado')} ·{/if}
                    <time>{formatTime(msg.ts)}</time>
                  </span>
                </div>
                {#each msg.links as link (link.url)}
                  <LinkCard {link} />
                {/each}
              </div>
              {#if msg.reactions.length > 0}
                <div class="reactions">
                  {#each msg.reactions as reaction (reaction.emoji)}
                    <button
                      class="chip"
                      class:on={reaction.mine}
                      onclick={() => react(msg, reaction.emoji)}
                      title={reaction.mine ? t('Quitar tu reacción') : t('Reaccionar también')}
                      aria-pressed={reaction.mine}
                    >
                      <span class="emoji">{reaction.emoji}</span>
                      {reaction.count}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
            <div class="tools">
              <button
                onclick={(e) => openMenuAt(e, msg, true)}
                title={t('Reaccionar')}
                aria-label={t('Reaccionar')}
              >
                <Icon name="smile" size={16} />
              </button>
              <button onclick={() => startReply(msg)} title={t('Responder')} aria-label={t('Responder')}>
                <Icon name="reply" size={16} />
              </button>
              <button
                onclick={(e) => openMenuAt(e, msg, false)}
                title={t('Más acciones')}
                aria-label={t('Más acciones')}
                aria-haspopup="menu"
              >
                <Icon name="more" size={16} />
              </button>
            </div>
            {#if !thread}
              {@const inside = msg.thread}
              {@const unsent =
                app.thread?.root.id !== msg.id &&
                !!app.chatId &&
                drafts.pendingThread(app.chatId, msg.id)}
              {@const label = inside
                ? inside.unread
                  ? tn(
                      inside.count,
                      'Conversación: {n} mensaje, con novedades',
                      'Conversación: {n} mensajes, con novedades',
                    )
                  : tn(inside.count, 'Conversación: {n} mensaje', 'Conversación: {n} mensajes')
                : t('Iniciar conversación')}
              <button
                class="thread-btn"
                class:has={!!inside || unsent}
                class:unread={!!inside?.unread}
                class:open={app.thread?.root.id === msg.id}
                onclick={() => openThread(msg)}
                title={unsent ? `${label}. ${t('Borrador')}` : label}
                aria-label={unsent ? `${label}. ${t('Borrador')}` : label}
              >
                <Icon name={unsent ? 'pencil' : 'thread'} size={16} />
                {#if inside}<span class="count">{inside.count > 99 ? '99+' : inside.count}</span>{/if}
              </button>
            {/if}
          </article>
          {/if}
        {/each}
      </div>
    {/if}
  </div>
  {#if !thread && app.thread && !app.thread.task && !app.thread.article}
    <aside class="thread-panel" aria-label={t('Conversación')}>
      <Self thread />
    </aside>
  {/if}
  </div>

  {#if silenced}
    <p class="silenced" role="status"><Icon name="micOff" size={18} /> {silencedNote}</p>
  {/if}
  <div class="compose" hidden={silenced}>
    <!-- En teléfono, un solo botón para las dos cosas: el sitio es para escribir. -->
    {#if !thread && !tablet.phone}
    <button
      bind:this={artifactsBtn}
      class="extra"
      class:open={extras === 'artifacts'}
      type="button"
      onclick={() => (extras = extras === 'artifacts' ? null : 'artifacts')}
      title={t('Artefactos')}
      aria-label={t('Artefactos')}
      aria-haspopup="menu"
      aria-expanded={extras === 'artifacts'}
    >
      <Icon name="plus" size={20} />
    </button>
    {/if}
    <button
      bind:this={attachBtn}
      class="extra"
      class:open={extras === 'attach'}
      type="button"
      onclick={() => (extras = extras === 'attach' ? null : 'attach')}
      title={plus ? t('Añadir') : t('Adjuntar')}
      aria-label={plus ? t('Añadir') : t('Adjuntar')}
      aria-haspopup="menu"
      aria-expanded={extras === 'attach'}
    >
      <Icon name={plus ? 'plus' : 'paperclip'} size={20} />
    </button>
    <div class="bar">
    {#if mentionOptions.length > 0}
      <ul class="mention-list" id="mention-list" role="listbox" aria-label={t('Mencionar')}>
        {#each mentionOptions as option, i (option.key)}
          <li
            role="option"
            aria-selected={i === mentionIndex}
            class:on={i === mentionIndex}
            onmousedown={(e) => {
              // Sin esto el cuadro de texto pierde el foco y la lista se cierra.
              e.preventDefault();
              void pickMention(option.handle);
            }}
            onmouseenter={() => (mentionIndex = i)}
          >
            {#if option.id}
              <Avatar id={option.id} name={option.name} size={24} />
            {:else}
              <span class="everyone"><Icon name="users" size={14} /></span>
            {/if}
            <span class="mention-name">{option.name}</span>
            <span class="mention-handle">@{option.handle}</span>
          </li>
        {/each}
      </ul>
    {/if}
    {#if editing || replyingTo}
      <div class="banner">
        <Icon name={editing ? 'pencil' : 'reply'} size={16} />
        <span class="banner-text">
          {#if editing}
            {t('Editando tu mensaje')}
          {:else if replyingTo}
            <Rich
              text={t('Respondiendo a {name}:')}
              values={{ name: replyingTo.mine ? t('ti') : replyingTo.authorName }}
            />
            {replyingTo.text || (replyingTo.sticker ? t('Sticker') : replyingTo.file?.name)}
          {/if}
        </span>
        <button class="icon-btn" onclick={cancelCompose} title={t('Cancelar (Esc)')} aria-label={t('Cancelar')}>
          <Icon name="x" size={16} />
        </button>
      </div>
    {/if}
    {#if staged.length > 0}
      <div class="staged-list">
        {#each staged as item, i (item)}
          {@const sending = upload?.item === item}
          <div class="staged" class:joined={editing || replyingTo || i > 0}>
            <span class="staged-thumb">
              {#if item.preview}
                <img src={item.preview} alt="" />
              {:else}
                <Icon name={item.kind} size={20} />
              {/if}
            </span>
            <span class="staged-info">
              <span class="staged-name">{item.file.name}</span>
              <span class="staged-sub">
                {#if sending && upload}
                  {t('Enviando… {percent} %', { percent: Math.round(upload.fraction * 100) })}
                {:else if upload}
                  {t('En cola')} · {files.formatSize(item.file.size)}
                {:else}
                  {files.formatSize(item.file.size)}
                {/if}
              </span>
              {#if sending && upload}
                <span class="track">
                  <span class="fill" style:width="{upload.fraction * 100}%"></span>
                </span>
              {/if}
            </span>
            {#if !upload || sending}
              <button
                class="icon-btn"
                onclick={() =>
                  upload ? upload.abort.abort() : (staged = staged.filter((s) => s !== item))}
                title={upload ? t('Cancelar envío') : t('Quitar archivo')}
                aria-label={upload
                  ? t('Cancelar envío')
                  : t('Quitar {name}', { name: item.file.name })}
              >
                <Icon name="x" size={16} />
              </button>
            {/if}
          </div>
        {/each}
        {#if !upload}
          <p class="staged-note">
            {t('Si recargas o cierras la página, tendrás que volver a elegir los archivos.')}
          </p>
        {/if}
      </div>
    {/if}
    <form
      class="composer"
      class:recording
      onsubmit={(e) => {
        e.preventDefault();
        void send();
      }}
    >
      <button
        class="emoji"
        type="button"
        data-picker-toggle
        onclick={togglePicker}
        disabled={!!upload}
        aria-expanded={!!picking}
        title={t('Emojis, stickers y GIFs')}
        aria-label={t('Emojis, stickers y GIFs')}
      >
        <Icon name="smile" />
      </button>
      <textarea
        bind:this={input}
        bind:value={draft}
        oninput={() => {
          resize();
          trackMention();
          trackCaret();
          keep();
        }}
        onkeydown={onKey}
        onkeyup={(e) => {
          trackCaret();
          if (!['ArrowUp', 'ArrowDown', 'Enter', 'Tab', 'Escape'].includes(e.key)) trackMention();
        }}
        onclick={() => {
          trackMention();
          trackCaret();
        }}
        onblur={() => {
          mentioning = null;
          trackCaret();
        }}
        role="combobox"
        aria-expanded={mentionOptions.length > 0}
        aria-controls="mention-list"
        aria-autocomplete="list"
        onpaste={onPaste}
        spellcheck={spell.on}
        rows="1"
        maxlength="4000"
        disabled={!!upload}
        placeholder={staged.length > 0 ? t('Añade un mensaje (opcional)') : placeholder}
        aria-label={placeholder}
      ></textarea>
      {#if !editing}
        <button
          class="emoji"
          type="button"
          onclick={record}
          disabled={!!upload || voiceNote.phase !== 'idle'}
          aria-disabled={!!recordBlock}
          title={recordBlock ?? t('Grabar un audio')}
          aria-label={recordBlock ? `${t('Grabar un audio')}. ${recordBlock}` : t('Grabar un audio')}
        >
          <Icon name="mic" />
        </button>
      {/if}
      <button
        class="send"
        type="submit"
        onmousedown={(e) => {
          // Sin esto se cerraría el teclado tras cada mensaje.
          if (tablet.phone) e.preventDefault();
        }}
        disabled={upload !== null || (staged.length === 0 && !draft.trim())}
        title={editing ? t('Guardar (Intro)') : t('Enviar (Intro)')}
        aria-label={editing ? t('Guardar cambios') : t('Enviar mensaje')}
      >
        <Icon name={editing ? 'check' : 'send'} />
      </button>
      {#if recording}
        <VoiceRecorder
          away={silenced || (!thread && app.tab !== 'chat')}
          onsend={sendAudio}
          oncancel={cancelAudio}
          editing={!!editing}
          onstopedit={cancelCompose}
        />
      {/if}
    </form>
    </div>
  </div>
  </div>
  <input
    bind:this={picker}
    type="file"
    multiple
    hidden
    onchange={() => attach(picker?.files)}
  />
  {#if dragging > 0}
    <div class="dropzone">
      <Icon name="paperclip" size={28} />
      <strong>{t('Suelta el archivo para adjuntarlo')}</strong>
      <span>
        {t('Uno o varios, hasta {max} cada uno. Podrás añadir un mensaje antes de enviar.', {
          max: files.formatSize(fileLimit),
        })}
      </span>
    </div>
  {/if}
</section>

{#if extras === 'attach' && attachBtn}
  <ComposerMenu
    title={plus ? t('Añadir') : t('Adjuntar')}
    options={plus ? [...ATTACH, ...ARTIFACTS] : ATTACH}
    anchor={attachBtn}
    onpick={(o) => (ARTIFACTS.includes(o) ? openArtifact(o.id) : pickFile(o.id))}
    onclose={() => (extras = null)}
  />
{:else if extras === 'artifacts' && artifactsBtn}
  <ComposerMenu
    title={t('Artefactos')}
    options={ARTIFACTS}
    anchor={artifactsBtn}
    onpick={(o) => openArtifact(o.id)}
    onclose={() => (extras = null)}
  />
{/if}

{#if menu}
  {@const target = menu.msg}
  <MessageMenu
    msg={target}
    x={menu.x}
    y={menu.y}
    emojiOnly={menu.emojiOnly}
    moderated={moderates(target)}
    onreact={(emoji) => react(target, emoji)}
    onmore={() => (reacting = { msg: target, x: menu!.x, y: menu!.y })}
    onreply={() => startReply(target)}
    onthread={thread ? undefined : () => openThread(target)}
    oncopy={() => copyText(target)}
    onedit={() => startEdit(target)}
    ondelete={() => (deleting = target)}
    onclose={() => (menu = null)}
  />
{/if}

{#if picking}
  <Picker
    x={picking.x}
    y={picking.y}
    onemoji={(emoji) => void insertText(emoji)}
    onsticker={sendSticker}
    ongif={(id) => sendPicked('sendGif', { id })}
    onclose={() => {
      picking = null;
      // En teléfono volvería a salir el teclado sin pedirlo.
      if (!tablet.phone) input?.focus();
    }}
  />
{/if}

{#if stickerInfo}
  <StickerCard
    msg={stickerInfo.msg}
    x={stickerInfo.x}
    y={stickerInfo.y}
    onclose={() => (stickerInfo = null)}
  />
{/if}

{#if reacting}
  {@const target = reacting.msg}
  <Picker
    x={reacting.x}
    y={reacting.y + 420}
    emojiOnly
    onemoji={(emoji) => {
      react(target, emoji);
      reacting = null;
    }}
    onclose={() => (reacting = null)}
  />
{/if}

{#if viewing}
  <MediaViewer
    file={viewing}
    files={media}
    onchange={(f) => (viewing = f)}
    onclose={() => (viewing = null)}
  />
{/if}

{#if polling}
  <PollDialog onclose={() => (polling = false)} />
{/if}

{#if deleting}
  <Modal title={t('Eliminar mensaje')} onclose={() => (deleting = null)}>
    <p class="preview">{deleting.text || deleting.file?.name}</p>
    <p class="hint">
      {#if deleting.file}{t('El archivo adjunto también se borrará de sus equipos.')}{/if}
      {t(
        'Se borrará para todos los miembros, también para quienes se conecten más tarde. No se puede deshacer.',
      )}
    </p>
    <div class="confirm">
      <button class="btn quiet" onclick={() => (deleting = null)}>{t('Cancelar')}</button>
      <button class="btn danger" onclick={confirmDelete}>{t('Eliminar mensaje')}</button>
    </div>
  </Modal>
{/if}

<style>
  .late {
    flex: 1;
    display: grid;
    place-items: center;
    padding: var(--s-5);
    color: var(--n-6);
    text-align: center;
  }
  .chat {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--canvas);
  }
  header {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: var(--top-h);
    padding: 0 var(--s-4);
    border-bottom: 1px solid var(--line);
  }
  h1 {
    font-size: var(--t-md);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .grow {
    flex: 1;
  }
  .gone {
    display: none !important;
  }
  .pane {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .tabs {
    flex: none;
    display: flex;
    gap: 2px;
    margin-left: var(--s-2);
    padding: 3px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .tabs button {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 28px;
    padding: 0 var(--s-3);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .tabs button:hover {
    color: var(--n-8);
  }
  .tabs button[aria-selected='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  /* Si no cabe todo (`fit` lo mide), ceden antes las pestañas que el nombre del
     canal. Primero, solo la abierta conserva el suyo; las demás lo dicen al
     pasar el ratón y a los lectores de pantalla. Al final, tampoco ella. */
  header:global([data-tight='1']) button[aria-selected='false'] .tab-name,
  header:global([data-tight='2']) button[aria-selected='false'] .tab-name,
  header:global([data-tight='3']) .tab-name,
  header:global([data-tight='4']) .tab-name {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  h1 {
    flex: none;
  }
  /* Ya con las pestañas compactas, un nombre largo se corta, pero siempre
     quedan unas diez letras a la vista. */
  header:global([data-tight='2']) h1,
  header:global([data-tight='3']) h1,
  header:global([data-tight='4']) h1 {
    flex: 0 1 auto;
    min-width: min(96px, calc(var(--chars, 12) * 1ch));
  }
  header:global([data-tight='3']) .tabs button,
  header:global([data-tight='4']) .tabs button {
    padding: 0 var(--s-2);
  }
  header:global([data-tight='3']) .find {
    width: 200px;
  }
  /* Ni así: mientras se busca, las pestañas se apartan. Vuelven al cerrar. */
  header.finding:global([data-tight='4']) .tabs {
    display: none;
  }
  header > .hint {
    flex: 0 1 auto;
    min-width: 0;
  }
  .search {
    position: relative;
    flex: none;
    display: flex;
  }
  .find {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    width: min(320px, 46vw);
    height: var(--control);
    padding: 0 var(--s-1) 0 var(--s-3);
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .find:focus-within {
    border-color: var(--line-focus);
  }
  .find input {
    flex: 1;
    min-width: 0;
    background: none;
    border: 0;
    outline: none;
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  .find input::placeholder {
    color: var(--n-6);
  }
  .find .icon-btn {
    width: 24px;
    height: 24px;
  }
  .spinner.small {
    width: 14px;
    height: 14px;
    flex: none;
  }
  .results {
    position: absolute;
    top: calc(100% + var(--s-2));
    right: 0;
    z-index: 4;
    width: min(420px, calc(100vw - 2 * var(--s-4)));
    max-height: min(60vh, 520px);
    overflow-y: auto;
    padding: var(--s-1);
    display: flex;
    flex-direction: column;
    gap: 2px;
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
  }
  .note {
    margin: 0;
    padding: var(--s-3);
    font-size: var(--t-sm);
    color: var(--n-6);
  }
  .note.error {
    color: var(--danger);
  }
  .hit {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    text-align: left;
    transition: background var(--fast);
  }
  .hit.active {
    background: var(--n-3);
  }
  .hit-text :global(svg) {
    display: inline-block;
    vertical-align: -2px;
    margin-right: var(--s-1);
  }
  .hit-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--s-3);
  }
  .hit-who {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    color: var(--n-8);
  }
  .hit-top .hint {
    flex: none;
  }
  .hit-text {
    font-size: var(--t-sm);
    color: var(--n-7);
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }
  .hit-text mark {
    background: var(--accent-soft);
    color: var(--n-8);
    border-radius: var(--r-xs);
    padding: 0 1px;
    font-weight: var(--w-strong);
  }
  .more {
    margin: var(--s-1);
  }
  .hash {
    color: var(--n-6);
    margin-right: calc(var(--s-2) * -1);
  }
  header :global(.dot) {
    border-color: var(--canvas);
  }
  .scroll-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  /* La conversación de un mensaje: un panel sobre el chat, que sigue debajo. */
  .thread-panel {
    position: absolute;
    right: var(--s-4);
    bottom: var(--s-3);
    z-index: 5;
    width: min(420px, calc(100% - 2 * var(--s-4)));
    height: min(560px, calc(100% - 2 * var(--s-3)));
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    background: var(--raised);
    box-shadow: var(--shadow-pop);
    animation: rise-in var(--enter);
  }
  /* Sin sitio para flotar, ocupa toda la zona de mensajes. */
  .narrow > .thread-panel {
    inset: 0;
    width: auto;
    height: auto;
    border: 0;
    border-radius: 0;
  }
  .chat.inner {
    min-height: 0;
    background: none;
  }
  .thread-head {
    height: 44px;
    gap: var(--s-2);
    padding: 0 var(--s-2) 0 var(--s-3);
    color: var(--n-6);
  }
  .thread-head h1 {
    font-size: var(--t-sm);
    color: var(--n-8);
  }
  .root {
    flex: none;
    display: flex;
    gap: var(--s-2);
    padding: var(--s-3);
    border-bottom: 1px solid var(--line);
    background: var(--raised);
  }
  .root-task {
    flex: none;
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--n-3);
    color: var(--n-7);
  }
  .root-task.done {
    background: var(--accent);
    color: var(--on-accent);
  }
  .tab-count {
    min-width: 16px;
    padding: 0 4px;
    border-radius: var(--r-xs);
    background: var(--accent);
    color: var(--on-accent);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
    line-height: 16px;
    text-align: center;
  }
  .root-body {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .root-who {
    display: flex;
    align-items: baseline;
    gap: var(--s-2);
    font-size: var(--t-sm);
    color: var(--n-8);
  }
  .root-who time {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .root-text {
    margin: 0;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    font-size: var(--t-sm);
    line-height: 1.45;
    color: var(--n-7);
  }
  .inner .messages {
    padding: var(--s-3) var(--s-3) var(--s-2);
  }
  .inner .stack {
    max-width: 82%;
  }
  .inner .compose {
    width: calc(100% - 2 * var(--s-3));
    margin-bottom: var(--s-3);
  }
  .scroller {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
  }
  /* Mientras se añaden mensajes arriba, el sitio lo guarda `loadOlder`. */
  .scroller.still {
    overflow-anchor: none;
  }
  .state {
    animation: fade-in var(--enter);
    margin: auto;
    max-width: 440px;
    padding: var(--s-6);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    text-align: center;
  }
  .state h2 {
    font-size: var(--t-lg);
  }
  .state .hint {
    font-size: var(--t-sm);
  }
  .messages {
    animation: fade-in var(--enter);
    width: 100%;
    max-width: 920px;
    margin: auto auto 0;
    padding: var(--s-4) var(--s-4) var(--s-2);
    display: flex;
    flex-direction: column;
  }
  .older {
    align-self: center;
    margin-bottom: var(--s-4);
  }
  .day {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    margin: var(--s-4) 0 var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .day::before,
  .day::after {
    content: '';
    flex: 1;
    height: 1px;
    background: var(--line);
  }
  /* Los mensajes ajenos van a la izquierda con avatar; los míos, a la
     derecha y sin él. */
  .msg {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    margin-top: 2px;
    border-radius: var(--r-md);
    transition: background var(--d-slow) var(--ease);
  }
  .msg.fresh {
    animation: rise-in var(--enter-slow);
  }
  .msg.flash {
    background: color-mix(in srgb, var(--accent) 26%, transparent);
    border-radius: var(--r-sm);
  }
  .msg.head {
    margin-top: var(--s-3);
  }
  .msg.mine {
    justify-content: flex-end;
  }
  .gutter {
    flex: none;
    width: 32px;
  }
  .stack {
    min-width: 0;
    max-width: min(72%, 560px);
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--s-1);
  }
  .mine .stack {
    align-items: flex-end;
  }
  .author {
    padding-left: var(--s-3);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    line-height: 1.3;
  }
  .bubble {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    max-width: 100%;
    padding: var(--s-2) var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    background: var(--bubble-other);
    color: var(--n-8);
  }
  .mine .bubble {
    border-color: transparent;
    background: var(--bubble-mine);
  }
  /* Un sticker va suelto, sin globo. */
  .bubble.bare,
  .mine .bubble.bare {
    padding: 0;
    border: 0;
    background: none;
  }
  .mine .bubble.bare {
    align-items: flex-end;
  }
  /* Fotos y vídeos: pegados al borde del globo, que los recorta con su propia
     curva. Todo lo demás conserva su margen. */
  .bubble.photo {
    position: relative;
    /* El ancho común. Una imagen muy alta o muy pequeña estrecha el globo, que
       va siempre ceñido a ella: ni franjas ni recortes. */
    width: max(
      var(--media-min),
      min(var(--media-w), var(--media-h) * var(--r, 99), var(--own, var(--media-w)))
    );
    gap: var(--s-2);
    padding: 0 0 var(--s-2);
    border: 0;
    overflow: hidden;
  }
  .bubble.photo > :global(:not(.media, .album)) {
    max-width: calc(100% - 2 * var(--s-3));
    margin-inline: var(--s-3);
  }
  .bubble.photo > .quote {
    margin-top: var(--s-2);
  }
  /* En una muy estrecha no se leería el texto ni la cita: cada cosa lleva su
     propio globo, debajo o encima de la imagen. */
  .bubble.photo.split {
    width: auto;
    align-items: flex-start;
    gap: 2px;
    padding: 0;
    border-radius: 0;
    background: none;
  }
  .mine .bubble.photo.split {
    align-items: flex-end;
  }
  .bubble.photo.split > :global(.media) {
    width: max(
      var(--media-min),
      min(var(--media-w), var(--media-h) * var(--r), var(--own, var(--media-w)))
    );
    border-radius: var(--r-lg);
  }
  .bubble.photo.split > :global(:not(.media)) {
    max-width: min(100%, var(--media-w));
    margin: 0;
  }
  .bubble.photo.split > .line {
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-lg);
    background: var(--bubble-other);
  }
  .mine .bubble.photo.split > .line {
    background: var(--bubble-mine);
  }
  .bubble.photo.split::after {
    display: none;
  }
  /* La línea de los globos ajenos va por encima de la foto, sin separarla. */
  .msg:not(.mine) .bubble.photo::after {
    content: '';
    position: absolute;
    inset: 0;
    border: 1px solid var(--line);
    border-radius: inherit;
    pointer-events: none;
  }
  /* Un audio: el propio globo es el reproductor, de borde a borde y del ancho
     de las fotos. Si no se puede reproducir, vuelve a ser un globo normal. */
  .bubble:has(> :global(.audio)) {
    width: var(--media-w);
    gap: 0;
    padding: 0 0 var(--s-2);
  }
  .bubble:has(> :global(.audio)) > :global(:not(.audio)) {
    max-width: calc(100% - 2 * var(--s-3));
    margin-inline: var(--s-3);
  }
  .bubble:has(> :global(.audio)) > .quote {
    margin-top: var(--s-2);
  }
  /* La hora ya va en la última fila del reproductor. */
  .bubble:has(> :global(.audio)) > .line.alone {
    display: none;
  }
  .bare .quote {
    background: var(--n-2);
  }
  .sticker {
    width: 144px;
    height: 144px;
    border-radius: var(--r-md);
    transition: transform var(--fast);
  }
  .sticker:hover {
    transform: scale(1.03);
  }
  @media (prefers-reduced-motion: reduce) {
    .sticker:hover {
      transform: none;
    }
  }
  /* La esquina junto al autor se afila en el primer mensaje del grupo. */
  .head:not(.mine) .bubble {
    border-top-left-radius: var(--r-xs);
  }
  .head.mine .bubble {
    border-top-right-radius: var(--r-xs);
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: flex-end;
    column-gap: var(--s-3);
  }
  .text {
    flex: 1 1 auto;
    min-width: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .text a {
    color: inherit;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, currentColor 45%, transparent);
    text-underline-offset: 2px;
  }
  .text a:hover {
    text-decoration-color: currentColor;
  }
  .meta {
    flex: none;
    font-size: var(--t-2xs);
    line-height: 1.6;
    color: var(--n-6);
    font-variant-numeric: tabular-nums;
  }

  /* Cita del mensaje al que se responde */
  .quote {
    display: flex;
    flex-direction: column;
    min-width: 0;
    max-width: 100%;
    padding: 2px var(--s-2);
    border-left: 2px solid var(--n-6);
    border-radius: 2px var(--r-sm) var(--r-sm) 2px;
    background: var(--quote);
    text-align: left;
    font-size: var(--t-xs);
    line-height: 1.4;
    transition: background var(--fast);
  }
  .quote:hover:not(:disabled) {
    background: var(--quote-hover);
  }
  .quote:disabled {
    border-left-color: var(--n-5);
    font-style: italic;
  }
  .quote-author {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .quote-text {
    color: var(--n-7);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Reacciones bajo la burbuja */
  .reactions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-1);
  }
  .mine .reactions {
    justify-content: flex-end;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    height: 24px;
    padding: 0 var(--s-2);
    border: 1px solid var(--line);
    border-radius: var(--r-full);
    background: var(--n-2);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
    font-variant-numeric: tabular-nums;
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .chip:hover {
    background: var(--n-3);
    border-color: var(--line-strong);
  }
  .chip.on {
    background: var(--n-4);
    border-color: var(--line-focus);
    color: var(--n-8);
  }
  /* Deshace el tamaño de botón que comparte nombre en la zona de escritura. */
  .chip .emoji {
    display: inline;
    width: auto;
    height: auto;
    color: inherit;
    font-size: var(--t-sm);
    line-height: 1;
  }
  .chip:hover .emoji {
    background: none;
  }

  /* Botones que aparecen al pasar el ratón, en el lado libre de la burbuja */
  .tools {
    flex: none;
    align-self: center;
    display: flex;
    padding: 2px;
    border-radius: var(--r-md);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    /* Escondidos del todo, no solo transparentes: así no se pulsan sin
       verlos ni queda su dibujo en pantalla al quitar el ratón. */
    visibility: hidden;
    opacity: 0;
    transition:
      opacity var(--fast),
      visibility var(--fast);
  }
  .mine .tools {
    order: -1;
  }
  .msg:hover .tools,
  .msg:focus-within .tools,
  .msg.active .tools {
    visibility: visible;
    opacity: 1;
  }
  .tools button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tools button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  /* El botón de la conversación va por fuera: a la izquierda en lo de
     otros y a la derecha en lo mío. */
  .thread-btn {
    position: relative;
    flex: none;
    align-self: center;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    visibility: hidden;
    opacity: 0;
    transition:
      opacity var(--fast),
      visibility var(--fast),
      background var(--fast),
      color var(--fast);
  }
  .spare {
    flex: none;
    width: 28px;
  }
  .msg:not(.mine) .spare,
  .msg:not(.mine) .thread-btn {
    order: -1;
  }
  .msg:hover .thread-btn,
  .msg:focus-within .thread-btn,
  .msg.active .thread-btn,
  .thread-btn.has,
  .thread-btn.open {
    visibility: visible;
    opacity: 1;
  }
  .thread-btn:hover,
  .thread-btn.open {
    background: var(--n-3);
    color: var(--n-8);
  }
  .thread-btn.has {
    color: var(--n-7);
  }
  .thread-btn.unread {
    color: var(--accent);
  }
  .count {
    position: absolute;
    top: -3px;
    right: -5px;
    min-width: 15px;
    padding: 0 3px;
    border-radius: var(--r-full);
    background: var(--n-4);
    color: var(--n-8);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
    line-height: 15px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
  .unread .count {
    background: var(--accent);
    color: var(--on-accent);
  }

  /* Zona de escritura */
  .mention {
    padding: 0 3px;
    border-radius: var(--r-xs);
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    color: var(--accent);
    font-weight: var(--w-strong);
  }
  .mention.me {
    background: color-mix(in srgb, var(--accent) 26%, transparent);
  }
  .msg.mine .mention {
    background: color-mix(in srgb, var(--n-8) 16%, transparent);
    color: inherit;
  }
  .msg.pinged {
    padding-block: var(--s-1);
    background: color-mix(in srgb, var(--accent) 9%, transparent);
    box-shadow: inset 2px 0 0 var(--accent);
  }
  .mention-list {
    position: absolute;
    left: 0;
    right: 0;
    bottom: calc(100% + var(--s-2));
    z-index: 5;
    margin: 0;
    padding: var(--s-1);
    list-style: none;
    max-height: 280px;
    overflow-y: auto;
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
  }
  .mention-list li {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--row);
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    cursor: pointer;
  }
  .mention-list li.on {
    background: var(--n-3);
  }
  .mention-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: var(--w-medium);
  }
  .mention-handle {
    flex: none;
    margin-left: auto;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .everyone {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    background: var(--n-4);
    color: var(--n-7);
  }
  .silenced {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    width: calc(100% - 2 * var(--s-4));
    max-width: calc(920px - 2 * var(--s-4));
    margin: 0 auto var(--s-4);
    padding: var(--s-3) var(--s-4);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .compose[hidden] {
    display: none;
  }
  .compose {
    flex: none;
    display: flex;
    align-items: flex-end;
    gap: var(--s-2);
    width: calc(100% - 2 * var(--s-4));
    max-width: calc(920px - 2 * var(--s-4));
    margin: 0 auto var(--s-4);
  }
  .banner {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-1) var(--s-1) var(--s-3);
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-bottom: 0;
    border-radius: var(--r-md) var(--r-md) 0 0;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .banner-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .banner :global(strong) {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .banner .icon-btn {
    width: 24px;
    height: 24px;
  }
  .banner + .composer {
    border-top-left-radius: 0;
    border-top-right-radius: 0;
  }
  .staged {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2);
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-bottom: 0;
    border-radius: var(--r-md) var(--r-md) 0 0;
  }
  .staged.joined {
    border-radius: 0;
  }
  .staged-list {
    max-height: 220px;
    overflow-y: auto;
  }
  .staged-list + .composer {
    border-top-left-radius: 0;
    border-top-right-radius: 0;
  }
  .staged-thumb {
    flex: none;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    overflow: hidden;
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--n-7);
  }
  .staged-thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .staged-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .staged-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: var(--w-medium);
    color: var(--n-8);
  }
  .staged-sub {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .staged-note {
    margin: 0;
    padding: var(--s-1) var(--s-3) var(--s-2);
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-block: 0;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .track {
    display: block;
    height: 3px;
    margin-top: 2px;
    border-radius: 2px;
    background: var(--n-4);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width var(--fast);
  }
  .dropzone {
    position: absolute;
    inset: var(--s-3);
    z-index: 5;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    border: 2px dashed var(--accent);
    border-radius: var(--r-lg);
    background: color-mix(in srgb, var(--n-0) 88%, transparent);
    color: var(--accent);
    text-align: center;
    pointer-events: none;
  }
  .dropzone strong {
    color: var(--n-8);
    font-size: var(--t-md);
  }
  .dropzone span {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .preview {
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-0);
    color: var(--n-7);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    max-height: 120px;
    overflow-y: auto;
  }
  .confirm {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .bar {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .extra {
    flex: none;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-2);
    color: var(--n-6);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .extra:hover,
  .extra.open {
    background: var(--n-3);
    border-color: var(--line-strong);
    color: var(--n-8);
  }
  .composer {
    flex: none;
    display: flex;
    align-items: flex-end;
    gap: var(--s-2);
    padding: var(--s-1);
    background: var(--n-2);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    transition: border-color var(--fast);
  }
  /* Lo escrito sigue ahí debajo, esperando a que se acabe de grabar. */
  .composer.recording > :global(:not(.recorder)) {
    display: none;
  }
  .composer:focus-within {
    border-color: var(--line-focus);
  }
  textarea {
    flex: 1;
    min-width: 0;
    resize: none;
    border: 0;
    outline: 0;
    background: none;
    color: var(--n-8);
    padding: 9px 0;
    line-height: 1.4;
    max-height: 200px;
  }
  .emoji {
    flex: none;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .emoji:hover:not(:disabled),
  .emoji[aria-expanded='true'] {
    background: var(--n-4);
    color: var(--n-8);
  }
  .emoji:disabled,
  .emoji[aria-disabled='true'] {
    opacity: 0.5;
  }
  textarea::placeholder {
    color: var(--n-6);
  }
  .send {
    flex: none;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: var(--r-sm);
    background: var(--primary);
    color: var(--on-primary);
    transition:
      background var(--fast),
      color var(--fast),
      transform var(--fast);
  }
  .send:active:not(:disabled) {
    transform: scale(0.94);
  }
  .send:hover:not(:disabled) {
    background: var(--primary-hover);
  }
  .send:disabled {
    background: transparent;
    color: var(--n-5);
  }
</style>
