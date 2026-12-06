// Puente con el nodo. Dentro de la app usa Tauri; en un navegador habla con
// el servidor de desarrollo (`?api=<puerto>`), que expone las mismas órdenes.

import { t } from './i18n.svelte';
import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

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
}
export interface Security {
  /** Dónde está la clave que cifra la base; `none` si no está cifrada. */
  keyStore: 'keyring' | 'file' | 'none';
  /** Ajuste guardado de no usar conexiones directas. */
  relayOnly: boolean;
  /** Si se sacan vistas previas de los enlaces que envío. */
  linkPreviews: boolean;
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
}
export interface Server {
  id: string;
  name: string;
  owner: string;
  isOwner: boolean;
  /** Soy administrador: gestiono canales e invitaciones. */
  isAdmin: boolean;
  icon: string | null;
  description: string;
  /** No aviso de lo nuevo de este servidor. */
  muted: boolean;
  /** Cualquier miembro puede invitar, no solo dueño y administradores. */
  invitesOpen: boolean;
  canInvite: boolean;
}
/** Una invitación mía que sigue valiendo. */
export interface Invite {
  id: string;
  code: string;
  created: number;
  expires: number | null;
  maxUses: number | null;
  uses: number;
}
export interface Channel {
  id: string;
  name: string;
  kind: 'text' | 'voice';
}
/** Dónde estoy yo y quién hay en cada canal de voz. */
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
  | { type: 'outdated' }
  | { type: 'artifacts'; chat: string; channel: string }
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
const devPort = new URLSearchParams(location.search).get('api') ?? '7701';
export const devBase = `http://127.0.0.1:${devPort}`;

/**
 * Dirección de la que la vista web puede cargar un adjunto ya descargado.
 * El nodo lo sirve por tramos, así que un vídeo no se carga entero.
 */
export function fileUrl(id: string): string {
  return inTauri ? convertFileSrc(id, 'media') : `${devBase}/file/${id}`;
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

export function onEvent(handler: (event: NodeEvent) => void): void {
  if (inTauri) {
    void listen<NodeEvent>('node', (e) => handler(e.payload));
  } else {
    const source = new EventSource(`${devBase}/events`);
    source.onmessage = (e) => handler(JSON.parse(e.data));
  }
}
