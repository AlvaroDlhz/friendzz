// Puente con el nodo. Dentro de la app usa Tauri; en un navegador habla con
// el servidor de desarrollo (`?api=<puerto>`), que expone las mismas órdenes.

import { invoke } from '@tauri-apps/api/core';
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
  icon: string | null;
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
export interface Member {
  id: string;
  name: string;
  online: boolean;
  isOwner: boolean;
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

export type NodeEvent =
  | { type: 'message'; chat: string; channel: string; message: Message }
  | { type: 'messageUpdated'; chat: string; message: Message }
  | { type: 'messageDeleted'; chat: string; id: string }
  | { type: 'peerStatus'; peer: string; online: boolean }
  | { type: 'profile'; peer: string; name: string }
  | { type: 'changed' }
  | { type: 'joinDenied'; server: string }
  | { type: 'outdated' }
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
const devBase = `http://127.0.0.1:${devPort}`;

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
    throw new Error(`No hay ningún nodo escuchando en ${devBase}`);
  }
  const body = await res.json();
  if (!res.ok) throw new Error(body?.error ?? 'Error desconocido');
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
