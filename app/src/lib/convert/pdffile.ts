// Escribir un PDF: objetos numerados, sus posiciones y el índice del final.

/** Comprime como lo espera un PDF (`FlateDecode`). */
export const deflate = (data: BlobPart): Promise<Blob> =>
  new Response(new Blob([data]).stream().pipeThrough(new CompressionStream('deflate'))).blob();

/** Un texto para los datos del PDF, en UTF-16 y sin nada que escapar. */
export function pdfText(text: string): string {
  let hex = 'FEFF';
  for (let i = 0; i < text.length; i++) hex += hex4(text.charCodeAt(i));
  return `<${hex}>`;
}

export const hex4 = (n: number) => n.toString(16).toUpperCase().padStart(4, '0');

export class PdfFile {
  #parts: BlobPart[] = [];
  #offsets: number[] = [0];
  #at = 0;

  constructor() {
    this.#put('%PDF-1.5\n');
    // Bytes altos: quien lo copie sabrá que no es texto.
    this.#put(new Uint8Array([0x25, 0xe2, 0xe3, 0xcf, 0xd3, 0x0a]));
  }

  #put(part: string | Blob | Uint8Array<ArrayBuffer>) {
    const bytes = typeof part === 'string' ? new TextEncoder().encode(part) : part;
    this.#parts.push(bytes);
    this.#at += bytes instanceof Blob ? bytes.size : bytes.length;
  }

  /** Un número para un objeto que se escribirá después. */
  reserve(): number {
    return this.#offsets.push(0) - 1;
  }

  /** `dict` son las entradas, sin los `<< >>`. */
  object(dict: string, stream?: Blob, id = this.reserve()): number {
    this.#offsets[id] = this.#at;
    if (stream) {
      this.#put(`${id} 0 obj\n<< ${dict} /Length ${stream.size} >>\nstream\n`);
      this.#put(stream);
      this.#put('\nendstream\nendobj\n');
    } else {
      this.#put(`${id} 0 obj\n<< ${dict} >>\nendobj\n`);
    }
    return id;
  }

  finish(root: number, info?: number): Blob {
    const start = this.#at;
    const total = this.#offsets.length;
    this.#put(`xref\n0 ${total}\n0000000000 65535 f \n`);
    for (const at of this.#offsets.slice(1)) this.#put(`${String(at).padStart(10, '0')} 00000 n \n`);
    const more = info ? ` /Info ${info} 0 R` : '';
    this.#put(`trailer\n<< /Size ${total} /Root ${root} 0 R${more} >>\nstartxref\n${start}\n%%EOF\n`);
    return new Blob(this.#parts, { type: 'application/pdf' });
  }
}
