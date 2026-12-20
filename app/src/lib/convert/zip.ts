// Lo justo del formato ZIP: sacar un archivo de dentro de un .docx, con
// límites porque viene de cualquiera, y juntar varios resultados en uno.
import { t } from '../i18n.svelte';
import { ConvertError, LIMITS } from './formats';

const broken = () => new ConvertError(t('El archivo está dañado o incompleto.'));
const tooBig = () => new ConvertError(t('Lo que lleva dentro es demasiado grande.'));

interface Entry {
  flags: number;
  method: number;
  packed: number;
  size: number;
  local: number;
}

/** Un ZIP abierto: solo se lee el índice, y cada archivo cuando se pide. */
export class Zip {
  /** Lo que se ha sacado ya, entre todo. */
  #taken = 0;

  private constructor(
    readonly file: Blob,
    readonly entries: Map<string, Entry>,
  ) {}

  static async open(file: Blob): Promise<Zip> {
    // El índice está al final, tras un comentario que puede ocupar 64 KB.
    const tailAt = Math.max(0, file.size - 65_557);
    const tail = new DataView(await file.slice(tailAt).arrayBuffer());
    let end = tail.byteLength - 22;
    while (end >= 0 && tail.getUint32(end, true) !== 0x06054b50) end--;
    if (end < 0) throw broken();
    const count = tail.getUint16(end + 10, true);
    const size = tail.getUint32(end + 12, true);
    const at = tail.getUint32(end + 16, true);
    if (count > LIMITS.entries || size > 4 * 1024 * 1024) throw tooBig();
    if (at + size > file.size) throw broken();

    const index = new DataView(await file.slice(at, at + size).arrayBuffer());
    const text = new TextDecoder();
    const entries = new Map<string, Entry>();
    for (let i = 0, p = 0; i < count; i++) {
      if (p + 46 > index.byteLength || index.getUint32(p, true) !== 0x02014b50) throw broken();
      const nameSize = index.getUint16(p + 28, true);
      const next = p + 46 + nameSize + index.getUint16(p + 30, true) + index.getUint16(p + 32, true);
      if (next > index.byteLength) throw broken();
      entries.set(text.decode(new Uint8Array(index.buffer, p + 46, nameSize)), {
        flags: index.getUint16(p + 8, true),
        method: index.getUint16(p + 10, true),
        packed: index.getUint32(p + 20, true),
        size: index.getUint32(p + 24, true),
        local: index.getUint32(p + 42, true),
      });
      p = next;
    }
    return new Zip(file, entries);
  }

  async read(name: string): Promise<Uint8Array<ArrayBuffer>> {
    const entry = this.entries.get(name);
    if (!entry) throw broken();
    if (entry.flags & 1) throw new ConvertError(t('Tiene contraseña. Quítasela y vuelve a probar.'));
    const room = Math.min(LIMITS.unzipped, LIMITS.unzippedAll - this.#taken);
    if (entry.size > room) throw tooBig();
    const head = new DataView(await this.file.slice(entry.local, entry.local + 30).arrayBuffer());
    if (head.byteLength < 30 || head.getUint32(0, true) !== 0x04034b50) throw broken();
    const from = entry.local + 30 + head.getUint16(26, true) + head.getUint16(28, true);
    if (from + entry.packed > this.file.size) throw broken();
    const out = await inflate(this.file.slice(from, from + entry.packed), entry.method, room);
    this.#taken += out.length;
    return out;
  }
}

/** Descomprime contando lo que sale: lo que el ZIP declara puede ser mentira. */
async function inflate(data: Blob, method: number, room: number): Promise<Uint8Array<ArrayBuffer>> {
  if (method !== 0 && method !== 8) throw broken();
  const stream = method === 8 ? data.stream().pipeThrough(new DecompressionStream('deflate-raw')) : data.stream();
  const reader = stream.getReader();
  const parts: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read().catch(() => {
      throw broken();
    });
    if (done) break;
    total += value.length;
    if (total > room) {
      void reader.cancel().catch(() => {});
      throw tooBig();
    }
    parts.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

const CRC = Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
  return n >>> 0;
});

async function crc32(blob: Blob): Promise<number> {
  let crc = 0xffffffff;
  for (let at = 0; at < blob.size; at += 4 * 1024 * 1024) {
    const bytes = new Uint8Array(await blob.slice(at, at + 4 * 1024 * 1024).arrayBuffer());
    for (const byte of bytes) crc = CRC[(crc ^ byte) & 255] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

/** Junta archivos en un ZIP. Sin comprimir: casi todos ya lo están. */
export async function zip(files: { name: string; blob: Blob }[]): Promise<Blob> {
  const used = new Set<string>();
  const parts: BlobPart[] = [];
  const index: BlobPart[] = [];
  let at = 0;
  let indexSize = 0;
  for (const file of files) {
    let name = file.name;
    for (let n = 2; used.has(name.toLowerCase()); n++) name = file.name.replace(/(\.[^.]*)?$/, ` (${n})$1`);
    used.add(name.toLowerCase());
    const label = new TextEncoder().encode(name);
    // Los campos comunes a las dos cabeceras: versión, nombre en UTF-8, sin
    // comprimir, fecha fija (1-1-1980), suma y tamaños.
    const common = new DataView(new ArrayBuffer(26));
    common.setUint16(0, 20, true);
    common.setUint16(2, 0x800, true);
    common.setUint16(8, 0x21, true);
    common.setUint32(10, await crc32(file.blob), true);
    common.setUint32(14, file.blob.size, true);
    common.setUint32(18, file.blob.size, true);
    common.setUint16(22, label.length, true);
    parts.push(new Uint8Array([0x50, 0x4b, 3, 4]), common.buffer, label, file.blob);
    const rest = new DataView(new ArrayBuffer(14));
    rest.setUint32(10, at, true);
    index.push(new Uint8Array([0x50, 0x4b, 1, 2, 20, 0]), common.buffer, rest.buffer, label);
    at += 30 + label.length + file.blob.size;
    indexSize += 46 + label.length;
  }
  const end = new DataView(new ArrayBuffer(22));
  end.setUint32(0, 0x06054b50, true);
  end.setUint16(8, files.length, true);
  end.setUint16(10, files.length, true);
  end.setUint32(12, indexSize, true);
  end.setUint32(16, at, true);
  return new Blob([...parts, ...index, end.buffer], { type: 'application/zip' });
}
