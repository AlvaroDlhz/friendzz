// Archivos adjuntos: prepararlos para enviar, leerlos del nodo y guardarlos.

import { i18n, t } from './i18n.svelte';
import { invoke } from '@tauri-apps/api/core';
import { call, inTauri, type FileInfo } from './api';

/** El máximo de una conversación directa, y el de un servidor mientras su dueño no elija otro. */
export const DEFAULT_FILE_LIMIT = 100 * 1024 * 1024;
/** Los máximos entre los que elige el dueño de un servidor. */
export const FILE_LIMITS = [10, 25, 100, 500, 2048].map((mb) => mb * 1024 * 1024);
/** Bytes que se entregan al nodo en cada llamada. */
const UPLOAD_CHUNK = 720 * 1024;
/** Bytes en claro de cada tramo que devuelve `readFile`. */
const READ_PART = 16 * 64 * 1024;
const THUMB_SIDE = 480;
const THUMB_BYTES = 30 * 1024;

const IMAGE_TYPES = ['image/jpeg', 'image/png', 'image/webp', 'image/gif'];
const VIDEO_TYPES = ['video/mp4', 'video/webm', 'video/ogg'];
/** Los que se oyen en el chat. Para el nodo son un archivo más. */
const AUDIO_EXTENSIONS: Record<string, string[]> = {
  'audio/webm': ['webm', 'weba'],
  'audio/ogg': ['ogg', 'oga', 'opus'],
  'audio/mp4': ['m4a', 'mp4'],
  'audio/mpeg': ['mp3'],
  'audio/wav': ['wav'],
};
export const AUDIO_TYPES = Object.keys(AUDIO_EXTENSIONS);
/** Para oírlo hay que tenerlo entero en memoria: los mayores solo se guardan. */
const MAX_AUDIO_BYTES = 50 * 1024 * 1024;

export type FileKind = 'image' | 'video' | 'file';

/** Tipo de un archivo por su extensión, para los que llegan sin él. */
const MIME_BY_EXT: Record<string, string> = {
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  png: 'image/png',
  webp: 'image/webp',
  gif: 'image/gif',
  mp4: 'video/mp4',
  m4v: 'video/mp4',
  webm: 'video/webm',
  ogv: 'video/ogg',
  pdf: 'application/pdf',
  txt: 'text/plain',
  zip: 'application/zip',
};

/**
 * Lee un archivo que se acaba de soltar sobre la ventana de la app. Ahí los
 * archivos llegan como rutas del disco, no como contenido.
 */
export async function fromDroppedPath(path: string): Promise<File> {
  const bytes = await invoke<ArrayBuffer>('read_dropped', { path });
  const name = path.split(/[\\/]/).pop() || 'archivo';
  const ext = name.includes('.') ? name.split('.').pop()!.toLowerCase() : '';
  return new File([bytes], name, { type: MIME_BY_EXT[ext] ?? 'application/octet-stream' });
}

export function kindOf(mime: string): FileKind {
  if (IMAGE_TYPES.includes(mime)) return 'image';
  if (VIDEO_TYPES.includes(mime)) return 'video';
  return 'file';
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) {
    return `${(mb / 1024).toLocaleString(i18n.locale, { maximumFractionDigits: 1 })} GB`;
  }
  const digits = mb < 10 ? 1 : 0;
  return `${mb.toLocaleString(i18n.locale, { minimumFractionDigits: digits, maximumFractionDigits: digits })} MB`;
}

// ── Estado de las descargas ───────────────────────────────────────────

export interface Transfer {
  state: 'downloading' | 'ready' | 'failed';
  done: number;
  size: number;
}

/** Lo último que el nodo ha dicho de cada archivo, por su huella. */
export const transfers = $state<Record<string, Transfer>>({});

export function onFileEvent(e: { id: string; done: number; size: number; state: Transfer['state'] }) {
  transfers[e.id] = { state: e.state, done: e.done, size: e.size };
}

export async function download(file: FileInfo) {
  transfers[file.id] = { state: 'downloading', done: 0, size: file.size };
  try {
    await call('download', { id: file.id });
  } catch (e) {
    transfers[file.id] = { state: 'failed', done: 0, size: file.size };
    throw e;
  }
}

// ── Lectura ───────────────────────────────────────────────────────────

function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  const raw = atob(text);
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

function toBase64(bytes: Uint8Array): string {
  let raw = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    raw += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(raw);
}

/** Lee del nodo el archivo entero, ya descifrado. */
export async function readBlob(file: FileInfo): Promise<Blob> {
  const parts: Uint8Array<ArrayBuffer>[] = [];
  const total = Math.max(1, Math.ceil(file.size / READ_PART));
  for (let part = 0; part < total; part++) {
    parts.push(fromBase64(await call<string>('readFile', { id: file.id, part })));
  }
  // Solo los tipos que se muestran llevan su tipo; el resto, ninguno.
  const shown = kindOf(file.mime) !== 'file' || AUDIO_TYPES.includes(file.mime);
  const type = shown ? file.mime : 'application/octet-stream';
  return new Blob(parts, { type });
}

// ── Programas ─────────────────────────────────────────────────────────

/** Extensiones de lo que el sistema ejecuta o instala al abrirlo. */
const PROGRAMS = new Set([
  // Windows
  'exe', 'msi', 'msix', 'appx', 'bat', 'cmd', 'com', 'scr', 'pif', 'cpl', 'dll', 'ps1', 'vbs',
  'vbe', 'js', 'jse', 'wsf', 'wsh', 'hta', 'lnk', 'url', 'reg', 'chm',
  // Linux y macOS
  'sh', 'bash', 'run', 'bin', 'desktop', 'appimage', 'deb', 'rpm', 'flatpakref', 'command',
  'app', 'dmg', 'pkg',
  // Varios sistemas
  'jar', 'py', 'pl', 'rb', 'apk',
  // Documentos de Office que llevan macros, e imágenes de disco
  'docm', 'xlsm', 'pptm', 'iso', 'img', 'vhd',
]);

/**
 * El nombre partido en lo de delante y su extensión real: la última, sin los
 * puntos y espacios de cola que Windows quita al guardar. Así `factura.pdf.exe`
 * se ve como lo que es.
 */
export function splitName(name: string): { stem: string; ext: string } {
  const clean = name.replace(/[. ]+$/, '');
  const dot = clean.lastIndexOf('.');
  if (dot <= 0 || dot === clean.length - 1) return { stem: name, ext: '' };
  return { stem: clean.slice(0, dot), ext: clean.slice(dot + 1) };
}

/** Si al abrirlo, el sistema lo ejecutaría o lo instalaría. */
export function isProgram(name: string): boolean {
  return PROGRAMS.has(splitName(name).ext.toLowerCase());
}

/**
 * Si se enseña con el reproductor de audio. El tipo lo dice quien lo envía, pero
 * se guarda con su extensión: si no es la de ese tipo, se le ve como lo que es.
 */
export function isAudio(file: FileInfo): boolean {
  const extensions = AUDIO_TYPES.includes(file.mime) ? AUDIO_EXTENSIONS[file.mime] : [];
  return (
    file.size <= MAX_AUDIO_BYTES && extensions.includes(splitName(file.name).ext.toLowerCase())
  );
}

/** «Mensaje de audio» en cada idioma: quien lo grabó pudo tener otro puesto. */
const VOICE_NAMES = new Set([
  'Mensaje de audio', 'Audio message', 'Message audio', 'Audionachricht', 'Messaggio audio',
  'Mensagem de áudio',
]);

/** Si es un audio grabado en friendzz: su nombre no dice nada a nadie. */
export const isVoice = (file: FileInfo): boolean => isAudio(file) && VOICE_NAMES.has(splitName(file.name).stem);

/** El programa que se va a guardar, mientras se pregunta si de verdad. */
export const saveCheck = $state<{ file: FileInfo | null }>({ file: null });
let answer: ((ok: boolean) => void) | null = null;

export function answerSaveCheck(ok: boolean) {
  saveCheck.file = null;
  answer?.(ok);
  answer = null;
}

function confirmProgram(file: FileInfo): Promise<boolean> {
  answer?.(false);
  saveCheck.file = file;
  return new Promise((resolve) => (answer = resolve));
}

/**
 * Guarda el archivo donde el usuario elija. Devuelve si se guardó. Antes de
 * guardar un programa se pregunta.
 */
export async function save(file: FileInfo): Promise<boolean> {
  if (isProgram(file.name) && !(await confirmProgram(file))) return false;
  if (inTauri) {
    try {
      return await invoke<boolean>('save_file', { id: file.id, name: file.name });
    } catch (e) {
      throw new Error(String(e));
    }
  }
  const url = URL.createObjectURL(await readBlob(file));
  const link = document.createElement('a');
  link.href = url;
  link.download = file.name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
  return true;
}

// ── Envío ─────────────────────────────────────────────────────────────

export interface Staged {
  file: File;
  kind: FileKind;
  /** Vista previa local, para imágenes y vídeos. */
  preview: string | null;
  thumb: Thumb | null;
}

interface Thumb {
  data: string;
  width: number;
  height: number;
}

/** Por qué no se puede enviar un archivo, o `null` si se puede. */
export function rejection(file: File, limit = DEFAULT_FILE_LIMIT): string | null {
  if (file.size === 0) return t('Ese archivo está vacío.');
  if (file.size > limit) {
    return t('Ese archivo ocupa {size}; aquí el máximo es {max}.', {
      size: formatSize(file.size),
      max: formatSize(limit),
    });
  }
  return null;
}

export async function stage(file: File): Promise<Staged> {
  const kind = kindOf(file.type);
  let thumb: Thumb | null = null;
  try {
    if (kind === 'image') thumb = await imageThumb(file);
    else if (kind === 'video') thumb = await videoThumb(file);
  } catch {
    // Sin miniatura se envía igual.
  }
  return {
    file,
    kind,
    preview: thumb ? `data:image/jpeg;base64,${thumb.data}` : null,
    thumb,
  };
}

/** Reduce una imagen a una miniatura JPEG que quepa en el mensaje. */
function shrink(source: CanvasImageSource, width: number, height: number): Thumb | null {
  if (!width || !height) return null;
  let side = THUMB_SIDE;
  for (let attempt = 0; attempt < 6; attempt++) {
    const scale = Math.min(1, side / Math.max(width, height));
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(width * scale));
    canvas.height = Math.max(1, Math.round(height * scale));
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    ctx.fillStyle = '#16191c';
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(source, 0, 0, canvas.width, canvas.height);
    const data = canvas.toDataURL('image/jpeg', 0.72).split(',')[1] ?? '';
    if (data.length * 0.75 <= THUMB_BYTES) return { data, width, height };
    side = Math.round(side * 0.75);
  }
  return null;
}

async function imageThumb(file: File): Promise<Thumb | null> {
  const bitmap = await createImageBitmap(file);
  try {
    return shrink(bitmap, bitmap.width, bitmap.height);
  } finally {
    bitmap.close();
  }
}

function videoThumb(file: File): Promise<Thumb | null> {
  return new Promise((resolve) => {
    const url = URL.createObjectURL(file);
    const video = document.createElement('video');
    const finish = (thumb: Thumb | null) => {
      clearTimeout(timer);
      URL.revokeObjectURL(url);
      resolve(thumb);
    };
    // Si el equipo no sabe leer ese vídeo, se envía sin miniatura.
    const timer = setTimeout(() => finish(null), 5000);
    video.muted = true;
    video.preload = 'auto';
    video.onerror = () => finish(null);
    video.onloadeddata = () => {
      video.currentTime = Math.min(1, (video.duration || 0) / 2);
    };
    video.onseeked = () => finish(shrink(video, video.videoWidth, video.videoHeight));
    video.src = url;
  });
}

/**
 * Entrega un archivo al nodo a trozos y devuelve con qué nombre lo tiene.
 * Si algo falla o se cancela, el nodo lo descarta.
 */
export async function upload(
  file: File,
  progress: (fraction: number) => void = () => {},
  signal?: AbortSignal,
): Promise<string> {
  const id = await call<string>('uploadBegin');
  try {
    for (let offset = 0; offset < file.size; offset += UPLOAD_CHUNK) {
      if (signal?.aborted) throw new DOMException('cancelado', 'AbortError');
      const piece = new Uint8Array(await file.slice(offset, offset + UPLOAD_CHUNK).arrayBuffer());
      await call('uploadAppend', { upload: id, data: toBase64(piece) });
      progress(Math.min(1, (offset + piece.length) / file.size));
    }
    if (signal?.aborted) throw new DOMException('cancelado', 'AbortError');
    return id;
  } catch (e) {
    discard(id);
    throw e;
  }
}

/** Le dice al nodo que un archivo entregado ya no se va a usar. */
export function discard(upload: string) {
  void call('uploadCancel', { upload }).catch(() => {});
}

/**
 * Entrega el archivo al nodo y envía el mensaje. `progress` recibe la
 * fracción entregada; `signal` permite cancelar.
 */
export async function send(
  target: { chat: string; channel?: string },
  staged: Staged,
  text: string,
  replyTo: string | undefined,
  progress: (fraction: number) => void,
  signal: AbortSignal,
  thread?: string,
) {
  const { file, thumb } = staged;
  const id = await upload(file, progress, signal);
  try {
    await call('sendFile', {
      ...target,
      upload: id,
      text,
      replyTo,
      thread,
      name: file.name || 'archivo',
      mime: file.type,
      thumb: thumb?.data,
      width: thumb?.width ?? 0,
      height: thumb?.height ?? 0,
    });
  } catch (e) {
    discard(id);
    throw e;
  }
}
