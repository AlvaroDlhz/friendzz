// Imágenes de un formato a otro, y de imágenes a PDF. Las lee el navegador, que
// ya las trata como de origen desconocido: un SVG en un <img> no ejecuta nada
// ni pide nada de fuera.
import { t } from '../i18n.svelte';
import { ConvertError, LIMITS, MIME, stopIf, type Quality, type Source, type Target } from './formats';

export const JPEG: Record<Quality, number> = { low: 0.6, medium: 0.82, high: 0.94 };

export function encode(canvas: HTMLCanvasElement, to: Target, quality: Quality): Promise<Blob> {
  return new Promise((resolve, reject) =>
    canvas.toBlob(
      (blob) => {
        if (blob && blob.type === MIME[to]) resolve(blob);
        else if (blob) reject(new ConvertError(t('Este navegador no sabe crear {format}.', { format: to })));
        else reject(new ConvertError(t('Al navegador no le queda memoria para esto.')));
      },
      MIME[to],
      to === 'png' ? undefined : JPEG[quality],
    ),
  );
}

/**
 * Si un PNG o un JPG llega hasta su marca de final. A una descarga a medias el
 * navegador le pinta lo que haya, sin avisar, y saldría media foto.
 */
async function whole(file: Blob, source: Source): Promise<boolean> {
  if (source !== 'png' && source !== 'jpg') return true;
  const view = new DataView(await file.arrayBuffer());
  const end = view.byteLength;
  if (source === 'png') {
    for (let p = 8; p + 12 <= end; p += 12 + view.getUint32(p)) {
      if (view.getUint32(p + 4) === 0x49454e44) return true; // IEND
    }
    return false;
  }
  // Las notas del principio pueden llevar una miniatura con su propio final:
  // se saltan, y se busca el final a partir de donde empieza la foto.
  let p = 2;
  while (p + 4 <= end && view.getUint8(p) === 0xff && view.getUint8(p + 1) !== 0xda) {
    p += view.getUint8(p + 1) === 0xff ? 1 : 2 + view.getUint16(p + 2);
  }
  for (; p + 2 <= end; p++) {
    if (view.getUint8(p) === 0xff && view.getUint8(p + 1) === 0xd9) return true;
  }
  return false;
}

/** Abre la imagen sin dibujarla todavía: antes se mira cuánto mide. */
async function load(file: Blob, source: Source): Promise<{ img: HTMLImageElement; width: number; height: number }> {
  const type = source === 'svg' ? 'image/svg+xml' : `image/${source === 'jpg' ? 'jpeg' : source}`;
  const url = URL.createObjectURL(new Blob([file], { type }));
  const img = new Image();
  try {
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve();
      img.onerror = () => reject(new ConvertError(t('La imagen está dañada o el navegador no sabe leerla.')));
      img.src = url;
    });
    let { naturalWidth: width, naturalHeight: height } = img;
    if (!width || !height) throw new ConvertError(t('La imagen está dañada o el navegador no sabe leerla.'));
    // Un SVG se puede dibujar a cualquier tamaño: que no salga diminuto.
    if (source === 'svg') {
      const grow = Math.max(1, 1024 / Math.max(width, height));
      width = Math.round(width * grow);
      height = Math.round(height * grow);
    }
    if (width * height > LIMITS.pixels || Math.max(width, height) > LIMITS.side) {
      throw new ConvertError(
        t('Mide {w} × {h}: es demasiado grande para el navegador.', { w: width, h: height }),
      );
    }
    return { img, width, height };
  } finally {
    // Ya está cargada; la dirección sobra.
    URL.revokeObjectURL(url);
  }
}

async function draw(file: Blob, source: Source, opaque: boolean): Promise<HTMLCanvasElement> {
  const { img, width, height } = await load(file, source);
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new ConvertError(t('Al navegador no le queda memoria para esto.'));
  if (opaque) {
    // JPG y PDF no tienen transparencia: sin esto saldría negra.
    ctx.fillStyle = '#fff';
    ctx.fillRect(0, 0, width, height);
  }
  ctx.drawImage(img, 0, 0, width, height);
  return canvas;
}

/** Una miniatura cuadrada. De paso comprueba que la imagen se puede usar. */
export async function thumb(file: Blob, source: Source): Promise<string> {
  const { img, width, height } = await load(file, source);
  if (!(await whole(file, source))) throw new ConvertError(t('El archivo está dañado o incompleto.'));
  const side = 80;
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = side;
  const scale = Math.max(side / width, side / height);
  const [w, h] = [width * scale, height * scale];
  canvas.getContext('2d')?.drawImage(img, (side - w) / 2, (side - h) / 2, w, h);
  return canvas.toDataURL('image/webp', 0.7);
}

/** Suelta la memoria de un lienzo sin esperar a que la recojan. */
export function free(canvas: HTMLCanvasElement) {
  canvas.width = canvas.height = 0;
}

export async function convertImage(
  file: Blob,
  source: Source,
  to: 'png' | 'jpg' | 'webp',
  quality: Quality,
  signal: AbortSignal,
): Promise<Blob> {
  const canvas = await draw(file, source, to === 'jpg');
  try {
    stopIf(signal);
    return await encode(canvas, to, quality);
  } finally {
    free(canvas);
  }
}

// ── A PDF ───────────────────────────────────────────────────────────────

interface Page {
  width: number;
  height: number;
  filter: 'DCTDecode' | 'FlateDecode';
  gray: boolean;
  data: Blob;
}

/** Un JPG corriente entra tal cual, sin perder nada. `null` si hay que rehacerlo. */
async function rawJpeg(file: Blob): Promise<Page | null> {
  const view = new DataView(await file.arrayBuffer());
  let p = 2;
  while (p + 9 < view.byteLength) {
    if (view.getUint8(p) !== 0xff) return null;
    const mark = view.getUint8(p + 1);
    if (mark === 0xff) {
      p++;
      continue;
    }
    const size = view.getUint16(p + 2);
    // La foto puede venir tumbada y con una nota que dice cómo girarla; el
    // PDF no la lee. Con cualquier nota de esas, se redibuja.
    if (mark === 0xe1 && view.getUint32(p + 4) === 0x45786966 && turned(view, p + 10, size)) return null;
    if (mark >= 0xc0 && mark <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(mark)) {
      const parts = view.getUint8(p + 9);
      // CMYK y 12 bits: mejor que los pase a color normal el navegador.
      if (mark > 0xc2 || view.getUint8(p + 4) !== 8 || (parts !== 1 && parts !== 3)) return null;
      const height = view.getUint16(p + 5);
      const width = view.getUint16(p + 7);
      if (!width || !height) return null;
      return { width, height, filter: 'DCTDecode', gray: parts === 1, data: file };
    }
    if (mark === 0xda || size < 2) return null;
    p += 2 + size;
  }
  return null;
}

/** Si la nota EXIF que empieza en `at` pide girar la foto. */
function turned(view: DataView, at: number, size: number): boolean {
  if (at + 8 > view.byteLength) return true;
  const little = view.getUint16(at) === 0x4949;
  const first = at + view.getUint32(at + 4, little);
  if (first + 2 > Math.min(view.byteLength, at + size)) return true;
  const count = view.getUint16(first, little);
  for (let i = 0; i < count; i++) {
    const entry = first + 2 + i * 12;
    if (entry + 12 > view.byteLength) return true;
    if (view.getUint16(entry, little) === 0x0112) return view.getUint16(entry + 8, little) !== 1;
  }
  return false;
}

async function pageOf(file: Blob, source: Source): Promise<Page> {
  if (source === 'jpg') {
    // Que se pueda abrir de verdad: la cabecera sola no lo garantiza.
    await load(file, source);
    const raw = await rawJpeg(file);
    if (raw) return raw;
  }
  const canvas = await draw(file, source, true);
  const { width, height } = canvas;
  try {
    // Capturas y dibujos, sin pérdida; lo muy grande, como foto.
    if (source !== 'jpg' && width * height <= 12_000_000) {
      const rgba = canvas.getContext('2d')!.getImageData(0, 0, width, height).data;
      const rgb = new Uint8Array(width * height * 3);
      for (let i = 0, j = 0; i < rgba.length; i += 4) {
        rgb[j++] = rgba[i];
        rgb[j++] = rgba[i + 1];
        rgb[j++] = rgba[i + 2];
      }
      const data = await new Response(
        new Blob([rgb]).stream().pipeThrough(new CompressionStream('deflate')),
      ).blob();
      return { width, height, filter: 'FlateDecode', gray: false, data };
    }
    return { width, height, filter: 'DCTDecode', gray: false, data: await encode(canvas, 'jpg', 'high') };
  } finally {
    free(canvas);
  }
}

export type Paper = 'image' | 'a4';

/** Una página por imagen, en el orden dado. */
export async function imagesToPdf(
  files: { file: Blob; source: Source }[],
  paper: Paper,
  progress: (fraction: number) => void,
  signal: AbortSignal,
): Promise<Blob> {
  const parts: BlobPart[] = [];
  const offsets: number[] = [];
  let at = 0;
  const put = (part: string | Blob | Uint8Array<ArrayBuffer>) => {
    const bytes = typeof part === 'string' ? new TextEncoder().encode(part) : part;
    parts.push(bytes);
    at += bytes instanceof Blob ? bytes.size : bytes.length;
  };
  const object = (id: number, body: string, stream?: Blob) => {
    offsets[id] = at;
    put(`${id} 0 obj\n${body}\n`);
    if (stream) {
      put('stream\n');
      put(stream);
      put('\nendstream\n');
    }
    put('endobj\n');
  };

  put('%PDF-1.4\n');
  // Bytes altos: quien lo copie sabrá que no es texto.
  put(new Uint8Array([0x25, 0xe2, 0xe3, 0xcf, 0xd3, 0x0a]));
  object(1, '<< /Type /Catalog /Pages 2 0 R >>');
  const kids = files.map((_, i) => `${3 + i * 3} 0 R`).join(' ');
  object(2, `<< /Type /Pages /Count ${files.length} /Kids [${kids}] >>`);

  for (const [i, item] of files.entries()) {
    stopIf(signal);
    const page = await pageOf(item.file, item.source);
    // A 96 puntos por pulgada, como la pantalla. Un PDF no pasa de 14.400.
    let w = page.width * 0.75;
    let h = page.height * 0.75;
    let boxW = w;
    let boxH = h;
    if (paper === 'a4') {
      [boxW, boxH] = w > h ? [841.89, 595.28] : [595.28, 841.89];
      const margin = 28;
      const scale = Math.min(1, (boxW - margin * 2) / w, (boxH - margin * 2) / h);
      w *= scale;
      h *= scale;
    } else {
      const scale = Math.min(1, 14_400 / Math.max(w, h));
      w = boxW = w * scale;
      h = boxH = h * scale;
    }
    const n = (value: number) => value.toFixed(2);
    const id = 3 + i * 3;
    object(
      id,
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${n(boxW)} ${n(boxH)}] ` +
        `/Resources << /XObject << /I ${id + 1} 0 R >> >> /Contents ${id + 2} 0 R >>`,
    );
    object(
      id + 1,
      `<< /Type /XObject /Subtype /Image /Width ${page.width} /Height ${page.height} ` +
        `/ColorSpace /${page.gray ? 'DeviceGray' : 'DeviceRGB'} /BitsPerComponent 8 ` +
        `/Filter /${page.filter} /Length ${page.data.size} >>`,
      page.data,
    );
    const content = `q ${n(w)} 0 0 ${n(h)} ${n((boxW - w) / 2)} ${n((boxH - h) / 2)} cm /I Do Q`;
    object(id + 2, `<< /Length ${content.length} >>`, new Blob([content]));
    progress((i + 1) / files.length);
  }

  const start = at;
  const total = 3 + files.length * 3;
  put(`xref\n0 ${total}\n0000000000 65535 f \n`);
  for (let id = 1; id < total; id++) put(`${String(offsets[id]).padStart(10, '0')} 00000 n \n`);
  put(`trailer\n<< /Size ${total} /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`);
  return new Blob(parts, { type: 'application/pdf' });
}
