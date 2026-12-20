// Leer un PDF con pdf.js, de Mozilla. Se descarga al usarlo por primera vez y
// analiza el archivo en su propio worker. Los programas que pueda llevar un PDF
// no se ejecutan: hace falta una pieza aparte (`pdf.sandbox`) que no se incluye.
import type { PDFDocumentProxy, PDFDocumentLoadingTask } from 'pdfjs-dist';
import { t } from '../i18n.svelte';
import { ConvertError, LIMITS, stopIf, type Quality } from './formats';
import { encode, free } from './images';

/** Puntos por pulgada al dibujar una página. */
const DPI: Record<Quality, number> = { low: 96, medium: 150, high: 240 };

async function load() {
  const [lib, worker] = await Promise.all([
    import('pdfjs-dist'),
    import('pdfjs-dist/build/pdf.worker.min.mjs?url'),
  ]);
  lib.GlobalWorkerOptions.workerSrc = worker.default;
  return lib;
}

/** Abre el PDF y lo cierra al acabar, pase lo que pase. */
async function withPdf<T>(
  file: Blob,
  signal: AbortSignal,
  use: (doc: PDFDocumentProxy) => Promise<T>,
): Promise<T> {
  const lib = await load().catch(() => {
    throw new ConvertError(t('No se pudo cargar el lector de PDF. Comprueba la conexión y vuelve a probar.'));
  });
  stopIf(signal);
  const base = new URL('pdfjs/', document.baseURI).href;
  const task: PDFDocumentLoadingTask = lib.getDocument({
    data: new Uint8Array(await file.arrayBuffer()),
    // Letras y descodificadores propios, que solo se piden si el PDF los usa.
    cMapUrl: `${base}cmaps/`,
    standardFontDataUrl: `${base}standard_fonts/`,
    wasmUrl: `${base}wasm/`,
    iccUrl: `${base}iccs/`,
    enableXfa: false,
    maxImageSize: LIMITS.pixels,
    verbosity: 0,
  });
  const stop = () => void task.destroy();
  signal.addEventListener('abort', stop, { once: true });
  try {
    return await use(await task.promise);
  } catch (e) {
    stopIf(signal);
    if (e instanceof ConvertError) throw e;
    const name = (e as Error)?.name;
    if (name === 'PasswordException') {
      throw new ConvertError(t('Tiene contraseña. Quítasela y vuelve a probar.'));
    }
    if (e instanceof RangeError) throw new ConvertError(t('Al navegador no le queda memoria para esto.'));
    throw new ConvertError(t('El archivo está dañado o incompleto.'));
  } finally {
    signal.removeEventListener('abort', stop);
    await task.destroy().catch(() => {});
  }
}

export const countPages = (file: Blob, signal: AbortSignal) =>
  withPdf(file, signal, (doc) => Promise.resolve(doc.numPages));

/**
 * Las páginas de algo como «1-3, 7». Vacío son todas. Devuelve `null` si no se
 * entiende o pide una que no existe.
 */
export function pageList(text: string, total: number): number[] | null {
  if (!text.trim()) return Array.from({ length: total }, (_, i) => i + 1);
  const found = new Set<number>();
  for (const part of text.split(',')) {
    const m = /^\s*(\d{1,6})\s*(?:[-–]\s*(\d{1,6})\s*)?$/.exec(part);
    if (!m) return null;
    const from = +m[1];
    const to = m[2] ? +m[2] : from;
    if (from < 1 || to < from || to > total) return null;
    for (let n = from; n <= to; n++) found.add(n);
  }
  return [...found].sort((a, b) => a - b);
}

function chosen(doc: PDFDocumentProxy, pages: string): number[] {
  const list = pageList(pages, doc.numPages);
  if (!list) {
    throw new ConvertError(
      t('No se entienden las páginas. Escribe algo como 1-3, 7. Tiene {n}.', { n: doc.numPages }),
    );
  }
  if (list.length > LIMITS.pages) {
    throw new ConvertError(
      t('Son {n} páginas y caben {max} cada vez. Elige unas cuantas.', { n: list.length, max: LIMITS.pages }),
    );
  }
  return list;
}

export function pdfToImages(
  file: Blob,
  to: 'png' | 'jpg',
  quality: Quality,
  pages: string,
  progress: (fraction: number) => void,
  signal: AbortSignal,
): Promise<{ page: number; total: number; blob: Blob }[]> {
  return withPdf(file, signal, async (doc) => {
    const list = chosen(doc, pages);
    const out: { page: number; total: number; blob: Blob }[] = [];
    for (const [i, number] of list.entries()) {
      stopIf(signal);
      const page = await doc.getPage(number);
      const size = page.getViewport({ scale: 1 });
      // Un plano enorme se dibuja más pequeño en vez de fallar.
      const scale = Math.min(
        DPI[quality] / 72,
        Math.sqrt(25_000_000 / (size.width * size.height)),
        8000 / Math.max(size.width, size.height),
      );
      const viewport = page.getViewport({ scale });
      const canvas = document.createElement('canvas');
      canvas.width = Math.max(1, Math.round(viewport.width));
      canvas.height = Math.max(1, Math.round(viewport.height));
      // Como para imprimir: el otro modo se para con la pestaña en segundo plano.
      const render = page.render({ canvas, viewport, intent: 'print' });
      const stop = () => render.cancel();
      signal.addEventListener('abort', stop, { once: true });
      try {
        await render.promise;
        out.push({ page: number, total: doc.numPages, blob: await encode(canvas, to, 'high') });
      } finally {
        signal.removeEventListener('abort', stop);
        free(canvas);
        page.cleanup();
      }
      progress((i + 1) / list.length);
    }
    return out;
  });
}

export function pdfText(
  file: Blob,
  pages: string,
  progress: (fraction: number) => void,
  signal: AbortSignal,
): Promise<string> {
  return withPdf(file, signal, async (doc) => {
    const list = chosen(doc, pages);
    const out: string[] = [];
    for (const [i, number] of list.entries()) {
      stopIf(signal);
      const page = await doc.getPage(number);
      const content = await page.getTextContent();
      out.push(
        content.items
          .map((item) => ('str' in item ? item.str + (item.hasEOL ? '\n' : '') : ''))
          .join('')
          .trim(),
      );
      page.cleanup();
      progress((i + 1) / list.length);
    }
    const text = out.join('\n\n').trim();
    if (!text) {
      throw new ConvertError(t('No tiene texto que sacar: parece escaneado. Prueba a pasarlo a PNG.'));
    }
    return text + '\n';
  });
}
