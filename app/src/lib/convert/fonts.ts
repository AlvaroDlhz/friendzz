// Las letras con las que se escribe un PDF: Liberation, que ocupa lo mismo que
// Arial, Times y Courier. Se sirven desde la propia web, solo las que hagan
// falta, y en el PDF entran solo los signos usados.
import { t } from '../i18n.svelte';
import { ConvertError } from './formats';
import { deflate, hex4, type PdfFile } from './pdffile';

export type Family = 'Sans' | 'Serif' | 'Mono';

/** Lo que el PDF necesita para dibujar; el resto del archivo sobra. */
const KEEP = ['cvt ', 'fpgm', 'glyf', 'head', 'hhea', 'hmtx', 'loca', 'maxp', 'prep'];

export class Font {
  /** Signos usados, con el texto que representan. */
  readonly used = new Map<number, string>();
  readonly ascent: number;
  /** Alto de una línea, en partes del tamaño de la letra. */
  readonly line: number;
  readonly #data: DataView<ArrayBuffer>;
  readonly #tables = new Map<string, { at: number; size: number }>();
  readonly #glyphs = new Map<number, number>();
  readonly #em: number;
  readonly #metrics: number;
  readonly #count: number;
  readonly #long: boolean;
  readonly name: string;

  constructor(name: string, bytes: ArrayBuffer) {
    this.name = name;
    const data = (this.#data = new DataView(bytes));
    for (let i = 0, p = 12; i < data.getUint16(4); i++, p += 16) {
      const tag = String.fromCharCode(...new Uint8Array(bytes, p, 4));
      this.#tables.set(tag, { at: data.getUint32(p + 8), size: data.getUint32(p + 12) });
    }
    const head = this.#at('head');
    const hhea = this.#at('hhea');
    this.#em = data.getUint16(head + 18);
    this.#long = data.getInt16(head + 50) === 1;
    this.ascent = data.getInt16(hhea + 4) / this.#em;
    this.line = this.ascent + (data.getInt16(hhea + 8) - data.getInt16(hhea + 6)) / this.#em;
    this.#metrics = data.getUint16(hhea + 34);
    this.#count = data.getUint16(this.#at('maxp') + 4);
    this.#readMap();
  }

  #at(tag: string): number {
    const table = this.#tables.get(tag);
    if (!table) throw new Error(`a la letra le falta ${tag}`);
    return table.at;
  }

  /** Qué signo dibuja cada carácter. */
  #readMap() {
    const data = this.#data;
    const cmap = this.#at('cmap');
    for (let i = 0; i < data.getUint16(cmap + 2); i++) {
      const at = cmap + data.getUint32(cmap + 8 + i * 8);
      if (data.getUint16(at) !== 4) continue;
      const size = data.getUint16(at + 6);
      for (let s = 0; s < size; s += 2) {
        const end = data.getUint16(at + 14 + s);
        const start = data.getUint16(at + 16 + size + s);
        const delta = data.getUint16(at + 16 + size * 2 + s);
        const offsetAt = at + 16 + size * 3 + s;
        const offset = data.getUint16(offsetAt);
        for (let code = start; code <= end && code !== 0xffff; code++) {
          let glyph = code;
          if (offset) glyph = data.getUint16(offsetAt + offset + (code - start) * 2);
          if (!offset || glyph) glyph = (glyph + delta) & 0xffff;
          if (glyph) this.#glyphs.set(code, glyph);
        }
      }
      return;
    }
  }

  glyph(code: number): number | undefined {
    return this.#glyphs.get(code);
  }

  /** Ancho de un signo, en partes del tamaño de la letra. */
  width(glyph: number): number {
    const n = Math.min(glyph, this.#metrics - 1);
    return this.#data.getUint16(this.#at('hmtx') + n * 4) / this.#em;
  }

  #outline(glyph: number): [number, number] {
    const loca = this.#at('loca');
    const read = (i: number) =>
      this.#long ? this.#data.getUint32(loca + i * 4) : this.#data.getUint16(loca + i * 2) * 2;
    return [read(glyph), read(glyph + 1)];
  }

  /** Los signos usados y los que los componen: una «á» lleva la «a» y la tilde. */
  #needed(): Set<number> {
    const glyf = this.#at('glyf');
    const all = new Set([0, ...this.used.keys()]);
    for (const glyph of all) {
      const [from, to] = this.#outline(glyph);
      if (to <= from || this.#data.getInt16(glyf + from) >= 0) continue;
      for (let p = glyf + from + 10, flags = 0x20; flags & 0x20; ) {
        flags = this.#data.getUint16(p);
        all.add(this.#data.getUint16(p + 2));
        p += 4 + (flags & 1 ? 4 : 2) + (flags & 8 ? 2 : flags & 0x40 ? 4 : flags & 0x80 ? 8 : 0);
      }
    }
    return all;
  }

  /** La letra con los huecos de lo que no se usa, sin cambiar la numeración. */
  #subset(): Uint8Array<ArrayBuffer> {
    const needed = this.#needed();
    const bytes = new Uint8Array(this.#data.buffer);
    const glyf = this.#at('glyf');
    const loca = new DataView(new ArrayBuffer((this.#count + 1) * 4));
    const outlines: Uint8Array[] = [];
    let size = 0;
    for (let glyph = 0; glyph < this.#count; glyph++) {
      loca.setUint32(glyph * 4, size);
      if (!needed.has(glyph)) continue;
      const [from, to] = this.#outline(glyph);
      outlines.push(bytes.subarray(glyf + from, glyf + to));
      size += to - from;
    }
    loca.setUint32(this.#count * 4, size);
    const shapes = new Uint8Array(size);
    let at = 0;
    for (const outline of outlines) {
      shapes.set(outline, at);
      at += outline.length;
    }

    const tables = KEEP.filter((tag) => this.#tables.has(tag)).map((tag) => {
      if (tag === 'glyf') return { tag, data: shapes };
      if (tag === 'loca') return { tag, data: new Uint8Array(loca.buffer) };
      const { at: from, size: length } = this.#tables.get(tag)!;
      const data = bytes.slice(from, from + length);
      // El índice de arriba va siempre en su forma larga.
      if (tag === 'head') new DataView(data.buffer).setInt16(50, 1);
      return { tag, data };
    });
    const pad = (n: number) => (n + 3) & ~3;
    const start = 12 + tables.length * 16;
    const out = new Uint8Array(start + tables.reduce((sum, table) => sum + pad(table.data.length), 0));
    const view = new DataView(out.buffer);
    const power = Math.floor(Math.log2(tables.length));
    view.setUint32(0, 0x00010000);
    view.setUint16(4, tables.length);
    view.setUint16(6, 16 << power);
    view.setUint16(8, power);
    view.setUint16(10, (tables.length - (1 << power)) * 16);
    let to = start;
    for (const [i, { tag, data }] of tables.entries()) {
      out.set(data, to);
      let sum = 0;
      for (let p = to; p < to + data.length; p += 4) sum = (sum + view.getUint32(p)) >>> 0;
      const entry = 12 + i * 16;
      for (let k = 0; k < 4; k++) out[entry + k] = tag.charCodeAt(k);
      view.setUint32(entry + 4, sum);
      view.setUint32(entry + 8, to);
      view.setUint32(entry + 12, data.length);
      to += pad(data.length);
    }
    return out;
  }

  /** La escribe en el PDF y devuelve su número. */
  async write(pdf: PdfFile): Promise<number> {
    const data = this.#subset();
    const file = pdf.object(`/Filter /FlateDecode /Length1 ${data.length}`, await deflate(data));
    const widths = [...this.used.keys()]
      .sort((a, b) => a - b)
      .map((glyph) => `${glyph} [${Math.round(this.width(glyph) * 1000)}]`);
    // Seis letras delante: así se marca una letra de la que solo va una parte.
    return writeFont(pdf, `FRNDZZ+${this.name}`, widths.join(' '), this.used, file, this.ascent);
  }
}

/** Letra con los signos por número, y la tabla para copiar y buscar el texto. */
export async function writeFont(
  pdf: PdfFile,
  name: string,
  widths: string,
  used: Map<number, string>,
  file?: number,
  ascent = 0.9,
): Promise<number> {
  const rows = [...used].map(([glyph, text]) => {
    let hex = '';
    for (let i = 0; i < text.length; i++) hex += hex4(text.charCodeAt(i));
    return `<${hex4(glyph)}> <${hex}>\n`;
  });
  let map =
    '/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n' +
    '/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n' +
    '/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n' +
    '1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n';
  for (let i = 0; i < rows.length; i += 100) {
    const some = rows.slice(i, i + 100);
    map += `${some.length} beginbfchar\n${some.join('')}endbfchar\n`;
  }
  map += 'endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n';
  const unicode = pdf.object('/Filter /FlateDecode', await deflate(map));
  const descriptor = pdf.object(
    `/Type /FontDescriptor /FontName /${name} /Flags 4 /FontBBox [-500 -300 1500 1000] /ItalicAngle 0 ` +
      `/Ascent ${Math.round(ascent * 1000)} /Descent -212 /CapHeight 700 /StemV 80` +
      (file ? ` /FontFile2 ${file} 0 R` : ''),
  );
  const cid = pdf.object(
    `/Type /Font /Subtype /CIDFontType2 /BaseFont /${name} /CIDToGIDMap /Identity ` +
      '/CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> ' +
      `/FontDescriptor ${descriptor} 0 R /DW 1000 /W [${widths}]`,
  );
  return pdf.object(
    `/Type /Font /Subtype /Type0 /BaseFont /${name} /Encoding /Identity-H ` +
      `/DescendantFonts [${cid} 0 R] /ToUnicode ${unicode} 0 R`,
  );
}

const files = new Map<string, ArrayBuffer>();

/** Baja una letra, o la reutiliza si ya se usó en esta visita. */
export async function loadFont(family: Family, bold: boolean, italic: boolean, signal: AbortSignal): Promise<Font> {
  const style = (bold ? 'Bold' : '') + (italic ? 'Italic' : '') || 'Regular';
  const name = `Liberation${family}-${style}`;
  let bytes = files.get(name);
  if (!bytes) {
    try {
      const reply = await fetch(new URL(`fonts/${name}.ttf`, document.baseURI), { signal });
      if (!reply.ok) throw new Error(String(reply.status));
      bytes = await reply.arrayBuffer();
      if (new DataView(bytes).getUint32(0) !== 0x00010000) throw new Error('no es una letra');
    } catch (e) {
      if ((e as Error)?.name === 'AbortError') throw e;
      throw new ConvertError(t('No se pudieron descargar las letras. Comprueba la conexión y vuelve a probar.'));
    }
    files.set(name, bytes);
  }
  return new Font(name, bytes);
}
