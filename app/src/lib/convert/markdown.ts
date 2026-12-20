// Markdown a texto y a HTML. Lo lee `wiki.ts`, que da piezas y nunca HTML: aquí
// se escriben las etiquetas, y todo lo que puso la persona va escapado.
import { blocks, inline, type Block, type List, type Span } from '../wiki';
import { i18n } from '../i18n.svelte';

type Piece = Block | { kind: 'deep'; level: number; spans: Span[] };

/** Los títulos de cuarto nivel en adelante, que la wiki no tiene, van aparte. */
function read(source: string): Piece[] {
  const out: Piece[] = [];
  let lines: string[] = [];
  let code = false;
  const flush = () => {
    if (lines.length > 0) out.push(...blocks(lines.join('\n')));
    lines = [];
  };
  for (const line of source.replace(/^﻿/, '').replace(/\r\n?/g, '\n').split('\n')) {
    if (/^\s*```/.test(line)) code = !code;
    const deep = code ? null : /^(#{4,6})\s+(.*?)\s*#*$/.exec(line);
    if (deep) {
      flush();
      out.push({ kind: 'deep', level: deep[1].length, spans: inline(deep[2]) });
    } else lines.push(line);
  }
  flush();
  return out;
}

const plain = (spans: Span[]) => spans.map((s) => s.text).join('');

export function markdownText(source: string): string {
  const list = (all: List, indent: string): string[] =>
    all.items.flatMap((item, i) => [
      indent +
        (all.style === 'ordered' ? `${i + 1}. ` : all.style === 'task' ? (item.checked ? '[x] ' : '[ ] ') : '- ') +
        plain(item.spans),
      ...item.lists.flatMap((inner) => list(inner, indent + '  ')),
    ]);
  const out = read(source).map((b) => {
    if (b.kind === 'list') return list(b, '').join('\n');
    if (b.kind === 'quote') return b.paras.map((p) => plain(p.spans)).join('\n');
    if (b.kind === 'code') return b.text;
    if (b.kind === 'rule') return '---';
    if (b.kind === 'toc') return '';
    if (b.kind === 'table') return b.rows.map((r) => r.map((c) => plain(c.spans)).join('\t')).join('\n');
    return plain(b.spans);
  });
  return out.filter(Boolean).join('\n\n') + '\n';
}

const ESCAPES: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
const esc = (text: string) => text.replace(/[&<>"]/g, (c) => ESCAPES[c]);

function spans(all: Span[]): string {
  return all
    .map((s) => {
      let out = esc(s.text);
      if (s.code) out = `<code>${out}</code>`;
      // En Markdown corriente, `__así__` es negrita, no subrayado.
      if (s.strong || s.under) out = `<strong>${out}</strong>`;
      if (s.em) out = `<em>${out}</em>`;
      if (s.strike) out = `<del>${out}</del>`;
      if (s.mark || s.bg) out = `<mark>${out}</mark>`;
      if (s.url && /^(https?|mailto):/i.test(s.url)) out = `<a href="${esc(s.url)}">${out}</a>`;
      return out;
    })
    .join('');
}

function html(b: Piece): string {
  if (b.kind === 'heading' || b.kind === 'deep') return `<h${b.level}>${spans(b.spans)}</h${b.level}>`;
  if (b.kind === 'para') return `<p>${spans(b.spans)}</p>`;
  if (b.kind === 'code') return `<pre><code>${esc(b.text)}</code></pre>`;
  if (b.kind === 'quote') return `<blockquote>${b.paras.map((p) => `<p>${spans(p.spans)}</p>`).join('')}</blockquote>`;
  if (b.kind === 'rule') return '<hr>';
  if (b.kind === 'toc') return '';
  if (b.kind === 'table') {
    const row = (cells: (typeof b.rows)[number], tag: string) =>
      `<tr>${cells.map((c) => `<${tag}>${spans(c.spans)}</${tag}>`).join('')}</tr>`;
    return `<table>${b.rows.map((r, i) => row(r, i === 0 ? 'th' : 'td')).join('\n')}</table>`;
  }
  const tag = b.style === 'ordered' ? 'ol' : 'ul';
  const items = b.items.map((item) => {
    const box = b.style === 'task' ? `<input type="checkbox" disabled${item.checked ? ' checked' : ''}> ` : '';
    return `<li>${box}${spans(item.spans)}${item.lists.map(html).join('')}</li>`;
  });
  return `<${tag}>${items.join('\n')}</${tag}>`;
}

const STYLE =
  'body{max-width:44rem;margin:2rem auto;padding:0 1rem;font:16px/1.6 system-ui,sans-serif}' +
  'pre{overflow:auto;padding:1rem;background:#f4f4f4}code{font-family:ui-monospace,monospace}' +
  'table{border-collapse:collapse}th,td{border:1px solid #ccc;padding:.3rem .6rem;text-align:left}' +
  'blockquote{margin-left:0;padding-left:1rem;border-left:3px solid #ccc}';

export function markdownHtml(source: string, title: string): string {
  return `<!doctype html>
<html lang="${i18n.locale}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>${esc(title)}</title>
<style>${STYLE}</style>
</head>
<body>
${read(source).map(html).filter(Boolean).join('\n')}
</body>
</html>
`;
}
