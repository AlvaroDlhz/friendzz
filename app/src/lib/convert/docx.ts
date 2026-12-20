// El texto de un Word: párrafos, listas y tablas, sin su aspecto.
import { t } from '../i18n.svelte';
import { ConvertError } from './formats';
import { Zip } from './zip';

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';

export async function docxText(file: Blob): Promise<string> {
  const xml = new TextDecoder().decode(await (await Zip.open(file)).read('word/document.xml'));
  // Word nunca lo escribe, y sirve para hacer crecer un texto sin fin.
  if (/<!DOCTYPE/i.test(xml)) throw new ConvertError(t('El archivo está dañado o incompleto.'));
  const doc = new DOMParser().parseFromString(xml, 'application/xml');
  const body = doc.getElementsByTagNameNS(W, 'body')[0];
  if (!body || doc.querySelector('parsererror')) {
    throw new ConvertError(t('El archivo está dañado o incompleto.'));
  }
  const text = blocks(body).join('\n').replace(/\n{3,}/g, '\n\n').trim();
  if (!text) throw new ConvertError(t('No tiene texto que sacar.'));
  return text + '\n';
}

/** Cada párrafo o tabla de `parent`, en orden. */
function blocks(parent: Element): string[] {
  const out: string[] = [];
  for (const el of parent.children) {
    if (el.localName === 'p') {
      const item = el.getElementsByTagNameNS(W, 'numPr').length > 0;
      const text = inline(el);
      out.push(item && text.trim() ? `- ${text}` : text);
    } else if (el.localName === 'tbl') {
      for (const row of rows(el)) out.push(row);
      out.push('');
    } else if (el.localName !== 'sectPr' && el.localName !== 'Fallback') {
      // Controles de contenido y demás envoltorios.
      out.push(...blocks(el));
    }
  }
  return out;
}

function rows(table: Element): string[] {
  return [...table.children]
    .filter((el) => el.localName === 'tr')
    .map((row) =>
      [...row.children]
        .filter((el) => el.localName === 'tc')
        .map((cell) => blocks(cell).join(' ').trim())
        .join('\t'),
    );
}

function inline(el: Element): string {
  let out = '';
  for (const child of el.children) {
    const name = child.localName;
    if (name === 't') out += child.textContent ?? '';
    else if (name === 'tab' && el.localName === 'r') out += '\t';
    else if (name === 'br' || name === 'cr') out += '\n';
    else if (name === 'noBreakHyphen') out += '-';
    else if (name === 'txbxContent') out += blocks(child).join('\n');
    // Lo que se borró con el control de cambios, y la copia para Word antiguos.
    else if (name !== 'del' && name !== 'Fallback' && !name.endsWith('Pr')) out += inline(child);
  }
  return out;
}
