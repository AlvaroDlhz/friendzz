// Qué es un archivo, mirando lo que lleva dentro y no cómo se llama, y a qué
// se puede convertir. Solo salen destinos que funcionan de verdad.
import { t } from '../i18n.svelte';

export type Source = 'png' | 'jpg' | 'webp' | 'gif' | 'bmp' | 'avif' | 'svg' | 'pdf' | 'docx' | 'md';
export type Target = 'png' | 'jpg' | 'webp' | 'pdf' | 'txt' | 'html';
export type Quality = 'low' | 'medium' | 'high';

/** Un fallo que ya lleva el mensaje para la persona. */
export class ConvertError extends Error {}

const MB = 1024 * 1024;
export const LIMITS = {
  /** Lo que pesa un archivo. */
  file: 100 * MB,
  /** Cuántos caben a la vez en la lista. */
  files: 50,
  /** Puntos de una imagen: por encima, el navegador se queda sin memoria. */
  pixels: 64_000_000,
  /** El lado más largo que admite un lienzo en Chrome. */
  side: 16_000,
  /** Páginas de PDF en una conversión. */
  pages: 200,
  /** Un .docx es un ZIP: archivos dentro y tamaño ya descomprimido. */
  entries: 4000,
  unzipped: 40 * MB,
  /** Lo que se saca de un mismo .docx, entre texto e imágenes. */
  unzippedAll: 200 * MB,
  /** Texto sin formato (Markdown). */
  text: 5 * MB,
};

export const LABEL: Record<Source | Target, string> = {
  png: 'PNG',
  jpg: 'JPG',
  webp: 'WebP',
  gif: 'GIF',
  bmp: 'BMP',
  avif: 'AVIF',
  svg: 'SVG',
  pdf: 'PDF',
  docx: 'Word',
  md: 'Markdown',
  txt: 'TXT',
  html: 'HTML',
};

export const MIME: Record<Target, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  webp: 'image/webp',
  pdf: 'application/pdf',
  txt: 'text/plain;charset=utf-8',
  html: 'text/html;charset=utf-8',
};

const IMAGES: Source[] = ['png', 'jpg', 'webp', 'gif', 'bmp', 'avif', 'svg'];
export const isImage = (source: Source) => IMAGES.includes(source);

export function targets(source: Source): Target[] {
  if (isImage(source)) {
    const all: Target[] = ['png', 'jpg', 'webp', 'pdf'];
    return all.filter((to) => (to as string) !== source);
  }
  if (source === 'pdf') return ['png', 'jpg', 'txt'];
  if (source === 'docx') return ['pdf', 'txt'];
  return ['html', 'txt'];
}

const ascii = (bytes: Uint8Array, from: number, to: number) =>
  String.fromCharCode(...bytes.subarray(from, to));

/** Reconoce el archivo, o falla diciendo por qué no se puede usar. */
export async function detect(file: File): Promise<Source> {
  if (file.size === 0) throw new ConvertError(t('Ese archivo está vacío.'));
  if (file.size > LIMITS.file) {
    throw new ConvertError(t('Es demasiado grande: caben hasta {n} MB.', { n: LIMITS.file / MB }));
  }
  const head = new Uint8Array(await file.slice(0, 1024).arrayBuffer());
  const start = ascii(head, 0, 16);
  if (start.startsWith('\x89PNG')) return 'png';
  if (start.startsWith('\xff\xd8\xff')) return 'jpg';
  if (start.startsWith('GIF8')) return 'gif';
  if (start.startsWith('BM')) return 'bmp';
  if (start.startsWith('RIFF') && start.slice(8, 12) === 'WEBP') return 'webp';
  if (start.slice(4, 8) === 'ftyp' && /^avi[fs]/.test(start.slice(8))) return 'avif';
  // La cabecera de un PDF puede ir un poco más adelante.
  if (ascii(head, 0, head.length).includes('%PDF-')) return 'pdf';
  if (start.startsWith('\xd0\xcf\x11\xe0')) {
    throw new ConvertError(
      t('Es un Word antiguo o tiene contraseña. Guárdalo como .docx sin contraseña.'),
    );
  }
  if (start.startsWith('PK\x03\x04') && /\.docx$/i.test(file.name)) return 'docx';
  const text = new TextDecoder().decode(head);
  if (/^﻿?\s*(<\?xml|<!--|<!DOCTYPE svg|<svg)/i.test(text) && (/<svg/i.test(text) || /\.svg$/i.test(file.name))) {
    return 'svg';
  }
  if (/\.(md|markdown)$/i.test(file.name) && !head.includes(0)) return 'md';
  throw new ConvertError(t('Este tipo de archivo no se puede convertir.'));
}

/** El nombre sin la extensión, para ponerle la nueva. */
export const stem = (name: string) => name.replace(/\.[^.]{1,8}$/, '') || name;

export function stopIf(signal: AbortSignal) {
  if (signal.aborted) throw new DOMException('cancelado', 'AbortError');
}
