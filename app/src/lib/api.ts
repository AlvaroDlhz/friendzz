// Puente con el nodo. Dentro de la app usa Tauri; en un navegador habla con
// el servidor de desarrollo (`?api=<puerto>`), que expone las mismas órdenes.

import { t } from './i18n.svelte';
import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { webCall, webEvents, webUpdating } from './web/client';
import { attachments } from './web/attachments.svelte';

/** Estado que elijo yo. */
export type OwnStatus = 'online' | 'away' | 'dnd' | 'invisible';
/** Estado que veo de otra persona. */
export type Status = 'online' | 'away' | 'dnd' | 'offline';

export interface Me {
  id: string;
  name: string;
  /** Huella de la foto, si tiene y ya está descargada. */
  avatar: string | null;
  status: OwnStatus;
  statusText: string;
  /** Mi @, sin la arroba. */
  handle: string;
  /** Lo elegí yo; si no, sale de mi nombre. */
  handleSet: boolean;
  /** A qué juego ahora, tal como lo ven los demás. */
  activity: Activity | null;
}
/** Juego en marcha y desde cuándo. */
export interface Activity {
  name: string;
  since: number;
}
/** Alguien que conozco y que está jugando ahora. */
export interface Player {
  id: string;
  name: string;
  avatar: string | null;
  game: string;
  since: number;
  /** Mi conversación directa con esa persona, si es contacto. */
  chat: string | null;
  /** Servidores que comparto con esa persona. */
  servers: string[];
}
/** Juego añadido a mano: cualquier programa con ese nombre de archivo. */
export interface ManualGame {
  name: string;
  exe: string;
}
/** Lo que este equipo sabe de a qué se juega en él. */
export interface Games {
  /** Si se enseña a los demás. */
  enabled: boolean;
  /** Si este programa puede mirar los programas abiertos. */
  available: boolean;
  /** Lo detectado, se enseñe o no. */
  playing: Activity | null;
  /** Juegos de las tiendas que se reconocen solos. */
  known: number;
  manual: ManualGame[];
}
/** Alguien de mis servidores, al buscarlo por su @. */
export interface Person {
  id: string;
  name: string;
  avatar: string | null;
  handle: string;
  /** Su @ es justo el buscado, no solo empieza igual. */
  exact: boolean;
  /** Servidores que comparto con esa persona. */
  servers: string[];
  isContact: boolean;
}
/** Una mención dentro del texto de un mensaje, en unidades UTF-16. */
export interface Mention {
  start: number;
  len: number;
  /** A quién; `null` es a todos. */
  id: string | null;
  /** Soy yo, o es a todos. */
  me: boolean;
}
export interface Security {
  /** Dónde está la clave que cifra la base; `none` si no está cifrada. */
  keyStore: 'keyring' | 'file' | 'browser' | 'none';
  /** Ajuste guardado de no usar conexiones directas. */
  relayOnly: boolean;
  /** Si se sacan vistas previas de los enlaces que envío. */
  linkPreviews: boolean;
  /** De quién se descargan solas las imágenes. */
  autoImages: 'all' | 'contacts' | 'none';
  /** Si ya está en uso; cambia al reiniciar. */
  relayOnlyActive: boolean;
  publicNetwork: boolean;
}
export interface Contact {
  id: string;
  chat: string;
  name: string;
  online: boolean;
  lastTs: number;
  avatar: string | null;
  status: Status;
  statusText: string;
  /** Me escribió sin que yo lo hubiera añadido y aún no he abierto su chat. */
  isNew: boolean;
  /** Su @; con `#` y unas letras de su clave si otro contacto lo repite. */
  handle: string;
  /** A qué juega ahora. */
  activity: Activity | null;
}
/** Lo último de una conversación o de un canal, y cuánto queda por leer. */
export interface InboxEntry {
  /** La conversación directa o el servidor. */
  chat: string;
  /** El canal, si es de un servidor. */
  channel: string | null;
  channelName: string | null;
  unread: number;
  /** Cuántos de ellos me mencionan. */
  mentions: number;
  last: Preview | null;
}
/** Un mensaje resumido, para enseñarlo en una lista. */
export interface Preview {
  authorName: string;
  mine: boolean;
  ts: number;
  text: string;
  attachment: 'image' | 'video' | 'file' | 'gif' | 'sticker' | 'poll' | null;
}
export interface Server {
  id: string;
  name: string;
  owner: string;
  isOwner: boolean;
  /** Aviso de cada mensaje de este servidor, no solo de las menciones. */
  notifyAll: boolean;
  /** Soy administrador: gestiono canales e invitaciones. */
  isAdmin: boolean;
  icon: string | null;
  description: string;
  /** No aviso de lo nuevo de este servidor. */
  muted: boolean;
  /** Cualquier miembro puede invitar, no solo dueño y administradores. */
  invitesOpen: boolean;
  canInvite: boolean;
  /** Me han silenciado: no puedo escribir aquí. */
  silenced: boolean;
  /** Hasta cuándo, si tiene fin. */
  silencedUntil: number | null;
  /** Mi @ en este servidor. */
  handle: string;
  /** Otro miembro lo tenía antes: aquí se me ve con la marca de mi clave. */
  handleClash: boolean;
  /** Quien lo aloja en su equipo, si su dueño lo ha puesto a alojar. */
  host: ServerHost | null;
  /** Lo más que puede ocupar cada archivo que se envíe, en bytes. */
  fileLimit: number;
  /** Cualquier miembro puede enviar archivos, no solo dueño y administradores. */
  filesOpen: boolean;
  canSendFiles: boolean;
}
/** Un servidor quitado de mi lista: sigo dentro, pero aquí no sale ni avisa. */
export interface HiddenServer {
  id: string;
  name: string;
  icon: string | null;
  isOwner: boolean;
  /** Lo sigue alojando este equipo. */
  hostedHere: boolean;
}
/** Quien aloja un servidor: su equipo lo guarda entero y lo da a los demás. */
export interface ServerHost {
  id: string;
  name: string;
  /** Es este equipo. */
  mine: boolean;
  online: boolean;
}
/** Alguien vetado en un servidor: no puede volver a entrar. */
export interface Ban {
  id: string;
  name: string;
  avatar: string | null;
}
/** Una invitación mía que sigue valiendo. */
export interface Invite {
  id: string;
  code: string;
  created: number;
  expires: number | null;
  maxUses: number | null;
  uses: number;
  /** Anulada al quitar un dispositivo que la conocía (cuenta en varios dispositivos). */
  voided?: 'device_removed';
}
export interface Channel {
  id: string;
  name: string;
  kind: ChannelKind;
}
/** Qué es un canal: se escribe en él, o es una llamada. */
export type ChannelKind = 'text' | 'voice' | 'video';
/** En los de voz y en los de vídeo se entra; en los demás se escribe. */
export const isCall = (kind: ChannelKind) => kind !== 'text';
/** El icono que distingue a cada tipo de canal. */
export const channelIcon = (kind: ChannelKind) =>
  ({ text: 'hash', voice: 'volume', video: 'video' })[kind];
/** Dónde estoy yo y quién hay en cada canal de voz. */
/** Una pantalla del equipo que se puede compartir. */
export interface ScreenInfo {
  /** Nombre que le da el sistema; con él se elige. */
  name: string;
  width: number;
  height: number;
  primary: boolean;
}

export interface VoiceState {
  current: {
    server: string;
    channel: string;
    muted: boolean;
    deafened: boolean;
    /** Por qué no funciona el micrófono o los altavoces, si falla alguno. */
    error: string | null;
    /** Si tengo la cámara encendida. */
    video: boolean;
    /** Por qué se apagó la cámara, si falló. */
    videoError: string | null;
    /** Si estoy compartiendo mi pantalla. */
    screen: boolean;
    /** Por qué se dejó de compartir, si falló. */
    screenError: string | null;
  } | null;
  participants: VoiceParticipant[];
}
export interface VoiceParticipant {
  server: string;
  channel: string;
  id: string;
  muted: boolean;
  deafened: boolean;
  speaking: boolean;
}
export interface AudioDevices {
  inputs: string[];
  outputs: string[];
  /** Elegidos por el usuario; `null` usa los del sistema. */
  input: string | null;
  output: string | null;
}
export interface Cameras {
  /** Las conectadas ahora, por su nombre. */
  cameras: string[];
  /** La elegida por el usuario; `null` usa la primera. */
  camera: string | null;
}
export interface Member {
  id: string;
  name: string;
  online: boolean;
  isOwner: boolean;
  isAdmin: boolean;
  isMe: boolean;
  avatar: string | null;
  status: Status | OwnStatus;
  statusText: string;
  /** Silenciado ahora mismo: no puede escribir. */
  silenced: boolean;
  silencedUntil: number | null;
  /** A qué juega ahora. */
  activity: Activity | null;
  /** Su @ en este servidor. */
  handle: string;
  /** Otro miembro tenía ese @ antes: se le ve con la marca de su clave. */
  handleClash: boolean;
  /** Ese @ se lo puso el dueño. */
  handleFixed: boolean;
}
export interface Message {
  id: string;
  author: string;
  authorName: string;
  ts: number;
  text: string;
  mine: boolean;
  edited: boolean;
  replyTo: Reply | null;
  reactions: Reaction[];
  file: FileInfo | null;
  /** Si es un sticker (su imagen va en `file`), de qué pack. */
  sticker: { pack: string; packName: string } | null;
  /** Vistas previas de sus enlaces, si quien lo envió las adjuntó. */
  links: LinkInfo[];
  /** Si es una encuesta (la pregunta va en `text`), sus opciones y votos. */
  poll: Poll | null;
  /** A quién menciona y en qué tramos del texto. */
  mentions: Mention[];
  /** Me menciona a mí (o a todos) y no es mío. */
  mentionsMe: boolean;
  /** Si va dentro de una conversación, el mensaje del que cuelga. */
  threadRoot: string | null;
  /** La conversación que cuelga de este mensaje; en uno de dentro, la suya. */
  thread: ThreadInfo | null;
}
/** Resumen de la conversación que cuelga de un mensaje. */
export interface ThreadInfo {
  count: number;
  /** Cuándo se escribió lo último. */
  last: number;
  /** Cuántos mensajes de otros no he visto. */
  unread: number;
  /** Es cosa mía: el mensaje del que cuelga es mío o he escrito en ella. */
  involved: boolean;
}
/** Una tarea de la lista de un canal. */
export type WikiKind = 'article' | 'skill';
/** Un artículo de la wiki de un canal. */
export interface WikiArticle {
  id: string;
  /** Una skill son instrucciones en Markdown, que se guardan tal cual. */
  kind: WikiKind;
  title: string;
  /** El texto entero; vacío en las listas, que llevan `excerpt`. */
  body: string;
  /** El comienzo del texto o, al buscar, el trozo donde aparece lo buscado. */
  excerpt: string;
  author: string;
  authorName: string;
  mine: boolean;
  created: number;
  /** Cuándo se escribió el texto actual. */
  edited: number;
  status: 'validated' | 'false' | 'unverified';
  /** Quiénes lo validan y quiénes lo marcan como falso. */
  up: number;
  down: number;
  /** Votos de ventaja que hacen falta para un veredicto. */
  need: number;
  /** Lo que dije yo: 1 lo valido, -1 lo marco como falso, 0 nada. */
  myVote: number;
  canDelete: boolean;
  /** La conversación que cuelga de él, si alguien ha escrito. */
  thread: ThreadInfo | null;
}
/** Un evento del calendario de un canal. */
export interface CalendarEvent {
  id: string;
  title: string;
  note: string;
  /**
   * Instantes en milisegundos. Si dura todo el día, la medianoche UTC del
   * primer y del último día.
   */
  start: number;
  end: number;
  allDay: boolean;
  /** Posición en la paleta de colores del calendario. */
  color: number;
  /** Solo lo ven las personas de `audience` y quien lo creó. */
  private: boolean;
  audience: { id: string; name: string }[];
}
export interface Task {
  id: string;
  title: string;
  note: string;
  /** A quién le toca. */
  assignee: string;
  assigneeName: string;
  /** Me toca a mí. */
  mine: boolean;
  done: boolean;
  doneAt: number | null;
  created: number;
  /** La conversación que cuelga de ella, si alguien ha escrito. */
  thread: ThreadInfo | null;
}
export interface Poll {
  options: PollOption[];
  /** Si se puede elegir más de una opción. */
  multiple: boolean;
  /** Cerrada por su autor: ya no se vota. */
  closed: boolean;
  /** Cuántas personas han votado. */
  voters: number;
}
export interface PollOption {
  text: string;
  votes: number;
  /** Si es una de las que elegí yo. */
  mine: boolean;
  /** Nombres de quienes la eligieron. */
  voters: string[];
}
/** Un pack de stickers mío o guardado. */
export interface StickerPack {
  id: string;
  name: string;
  /** Lo creé yo: puedo cambiarlo. */
  mine: boolean;
  /** Ya se sabe qué stickers tiene. */
  ready: boolean;
  stickers: StickerInfo[];
}
export interface StickerInfo {
  id: string;
  name: string;
  width: number;
  height: number;
  ready: boolean;
}
/** Un enlace de un mensaje, con lo que se sabe de él sin visitarlo. */
export interface LinkInfo {
  url: string;
  /** El sitio, para enseñarlo: «ejemplo.org». */
  host: string;
  title: string;
  description: string;
  site: string;
  /** Imagen como URL de datos. */
  image: string | null;
}
/** Un enlace de un chat, con el mensaje en el que se envió. */
export interface LinkItem {
  message: string;
  author: string;
  authorName: string;
  mine: boolean;
  ts: number;
  text: string;
  link: LinkInfo;
}
/** Archivo adjunto a un mensaje. */
export interface FileInfo {
  id: string;
  name: string;
  mime: string;
  size: number;
  kind: 'image' | 'video' | 'file';
  /** Miniatura como URL de datos. */
  thumb: string | null;
  width: number;
  height: number;
  /** Si ya está descargado en este equipo. */
  ready: boolean;
  /** Si de quien lo envió se aceptan imágenes sin pedirlas. */
  trusted: boolean;
}
export interface Reply {
  id: string;
  authorName: string;
  text: string;
  /** El mensaje citado se eliminó o aún no ha llegado. */
  missing: boolean;
}
export interface Reaction {
  emoji: string;
  count: number;
  mine: boolean;
}

/** Elemento del tablero tal como lo guarda el nodo: JSON sin interpretar. */
export interface BoardEntry {
  id: string;
  data: string;
  deleted: boolean;
}

export type NodeEvent =
  | { type: 'message'; chat: string; channel: string; message: Message }
  | { type: 'messageUpdated'; chat: string; message: Message }
  | { type: 'messageDeleted'; chat: string; id: string }
  | { type: 'peerStatus'; peer: string; online: boolean }
  | { type: 'profile'; peer: string; name: string }
  | { type: 'changed' }
  | { type: 'stickers' }
  | { type: 'joinDenied'; server: string }
  | { type: 'expelled'; server: string; name: string }
  | { type: 'serverDeleted'; server: string; name: string }
  | { type: 'mentioned'; chat: string; channel: string; message: Message }
  | { type: 'handleAssigned'; server: string; name: string; handle: string }
  | { type: 'outdated' }
  | { type: 'artifacts'; chat: string; channel: string }
  | { type: 'tasks'; chat: string; channel: string }
  | { type: 'tasksGone'; chat: string }
  | { type: 'wiki'; chat: string; channel: string }
  | { type: 'wikiGone'; chat: string }
  | { type: 'calendar'; chat: string }
  | {
      type: 'calendarInvited';
      chat: string;
      channel: string;
      title: string;
      start: number;
      allDay: boolean;
      by: string;
    }
  | { type: 'taskAssigned'; chat: string; channel: string; task: string; title: string; by: string }
  | { type: 'taskCompleted'; chat: string; channel: string; task: string; title: string; by: string }
  | { type: 'board'; chat: string; channel: string; items: BoardEntry[] }
  | { type: 'boardLive'; chat: string; channel: string; peer: string; data: string }
  | { type: 'voice' }
  | { type: 'speaking'; peer: string; on: boolean }
  | { type: 'micLevel'; level: number }
  | {
      type: 'file';
      id: string;
      done: number;
      size: number;
      state: 'downloading' | 'ready' | 'failed';
    };

export const inTauri = '__TAURI_INTERNALS__' in window;
const params = new URLSearchParams(location.search);
/**
 * El nodo corre dentro de esta misma página (WebAssembly), sin app ni
 * servidor de desarrollo. Con `?api=<puerto>` se usa el servidor de
 * desarrollo en su lugar.
 */
export const inWeb = !inTauri && !params.has('api');
const devPort = params.get('api') ?? '7701';
export const devBase = `http://127.0.0.1:${devPort}`;

/**
 * Dirección de la que la vista web puede cargar un adjunto ya descargado.
 * El nodo lo sirve por tramos, así que un vídeo no se carga entero. En el
 * navegador puede no haberla todavía: al leerla en un componente, llega sola.
 */
export function fileUrl(id: string): string | undefined {
  if (inTauri) return convertFileSrc(id, 'media');
  // En el navegador lo sirve `public/sw.js`.
  if (inWeb) return attachments.served ? `${import.meta.env.BASE_URL}archivo/${id}` : undefined;
  return `${devBase}/file/${id}`;
}

/** Abre un enlace web en el navegador del equipo. */
export function openLink(url: string): void {
  if (!/^https?:\/\//i.test(url)) return;
  if (inTauri) void invoke('open_link', { url });
  else window.open(url, '_blank', 'noopener,noreferrer');
}

export async function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  if (inTauri) {
    try {
      return await invoke<T>('call', { cmd, args });
    } catch (e) {
      throw new Error(String(e));
    }
  }
  if (inWeb) return webCall<T>(cmd, args);
  let res: Response;
  try {
    res = await fetch(`${devBase}/call/${cmd}`, { method: 'POST', body: JSON.stringify(args) });
  } catch {
    throw new Error(t('No hay ningún nodo escuchando en {address}', { address: devBase }));
  }
  const body = await res.json();
  if (!res.ok) throw new Error(body?.error ?? t('Error desconocido'));
  return body as T;
}

/** Avisa mientras el motor convierte los datos de una versión anterior, antes de abrir. */
export function onUpdating(handler: (done: number, total: number) => void): () => void {
  return inWeb ? webUpdating(handler) : () => {};
}

export function onEvent(handler: (event: NodeEvent) => void): void {
  if (inTauri) {
    void listen<NodeEvent>('node', (e) => handler(e.payload));
  } else if (inWeb) {
    webEvents((data) => handler(JSON.parse(data)));
  } else {
    const source = new EventSource(`${devBase}/events`);
    source.onmessage = (e) => handler(JSON.parse(e.data));
  }
}
