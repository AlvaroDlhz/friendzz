// El editor visual de los artículos de la wiki, sobre ProseMirror: qué
// puede llevar un artículo, cómo se pasa del texto guardado al documento
// que se edita y de vuelta, los atajos y las órdenes de la barra.
import {
  chainCommands,
  baseKeymap,
  exitCode,
  lift,
  setBlockType,
  toggleMark,
  wrapIn,
} from 'prosemirror-commands';
import { dropCursor } from 'prosemirror-dropcursor';
import { gapCursor } from 'prosemirror-gapcursor';
import { history, redo, redoDepth, undo, undoDepth } from 'prosemirror-history';
import {
  InputRule,
  inputRules,
  textblockTypeInputRule,
  undoInputRule,
  wrappingInputRule,
} from 'prosemirror-inputrules';
import { keymap } from 'prosemirror-keymap';
import {
  Fragment,
  Schema,
  Slice,
  type Mark,
  type MarkType,
  type Node,
  type NodeType,
  type ResolvedPos,
} from 'prosemirror-model';
import { liftListItem, sinkListItem, splitListItem, wrapInList } from 'prosemirror-schema-list';
import {
  EditorState,
  NodeSelection,
  Plugin,
  PluginKey,
  TextSelection,
  type Command,
  type Transaction,
} from 'prosemirror-state';
import {
  addColumnAfter,
  addColumnBefore,
  addRowAfter,
  addRowBefore,
  deleteColumn,
  deleteRow,
  deleteTable,
  goToNextCell,
  isInTable,
  mergeCells,
  splitCell,
  tableEditing,
  tableNodes,
} from 'prosemirror-tables';
import { Decoration, DecorationSet, EditorView, type NodeView } from 'prosemirror-view';
import {
  blocks,
  FONTS,
  same,
  source,
  type Align,
  type Block,
  type Cell,
  type List,
  type Para,
  type Span,
} from './wiki';

const web = (href: string | null) => (href && /^https?:\/\//i.test(href) ? { href } : false);

/** Cómo se coloca un párrafo: alineación e interlineado. */
const place = { align: { default: null }, lh: { default: null } };
const ALIGNS = ['center', 'right', 'justify'];
function placeDOM(attrs: Record<string, unknown>): Record<string, string> {
  const css = [
    attrs.align ? `text-align: ${attrs.align}` : '',
    attrs.lh ? `line-height: ${attrs.lh}` : '',
  ].filter(Boolean);
  const out: Record<string, string> = {};
  if (css.length > 0) out.style = css.join('; ');
  if (attrs.lh) out['data-lh'] = String(attrs.lh);
  return out;
}
function readPlace(dom: HTMLElement) {
  const lh = Number(dom.dataset.lh);
  return {
    align: ALIGNS.includes(dom.style.textAlign) ? dom.style.textAlign : null,
    lh: lh >= 1 && lh <= 3 ? lh : null,
  };
}
const HEX = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i;

export const schema = new Schema({
  nodes: {
    doc: { content: 'block+' },
    paragraph: {
      group: 'block',
      content: 'inline*',
      attrs: place,
      parseDOM: [{ tag: 'p', getAttrs: readPlace }],
      toDOM: (node) => ['p', placeDOM(node.attrs), 0],
    },
    // El título del artículo es el `h1` de la página: los de dentro empiezan
    // en `h2`. `data-level` guarda el nivel de verdad al copiar y pegar.
    heading: {
      group: 'block',
      content: 'inline*',
      attrs: { level: { default: 1 }, ...place },
      defining: true,
      parseDOM: [
        {
          tag: 'h1,h2,h3,h4,h5,h6',
          getAttrs: (dom) => {
            const own = Number(dom.dataset.level);
            return {
              level: own >= 1 && own <= 3 ? own : Math.min(3, Number(dom.tagName[1])),
              ...readPlace(dom),
            };
          },
        },
      ],
      toDOM: (node) => [
        `h${node.attrs.level + 1}`,
        { 'data-level': node.attrs.level, ...placeDOM(node.attrs) },
        0,
      ],
    },
    blockquote: {
      group: 'block',
      content: 'paragraph+',
      defining: true,
      parseDOM: [{ tag: 'blockquote' }],
      toDOM: () => ['blockquote', 0],
    },
    code_block: {
      group: 'block',
      content: 'text*',
      marks: '',
      code: true,
      defining: true,
      parseDOM: [{ tag: 'pre', preserveWhitespace: 'full' }],
      toDOM: () => ['pre', ['code', 0]],
    },
    horizontal_rule: {
      group: 'block',
      parseDOM: [{ tag: 'hr' }],
      toDOM: () => ['hr'],
    },
    bullet_list: {
      group: 'block list',
      content: 'list_item+',
      parseDOM: [{ tag: 'ul' }],
      toDOM: () => ['ul', 0],
    },
    ordered_list: {
      group: 'block list',
      content: 'list_item+',
      parseDOM: [{ tag: 'ol' }],
      toDOM: () => ['ol', 0],
    },
    task_list: {
      group: 'block list',
      content: 'list_item+',
      parseDOM: [{ tag: 'ul.tasks', priority: 60 }],
      toDOM: () => ['ul', { class: 'tasks' }, 0],
    },
    list_item: {
      content: 'paragraph list*',
      attrs: { checked: { default: false } },
      defining: true,
      parseDOM: [{ tag: 'li', getAttrs: (dom) => ({ checked: dom.dataset.checked === 'true' }) }],
      toDOM: (node) => ['li', { 'data-checked': String(node.attrs.checked) }, 0],
    },
    ...tableNodes({ tableGroup: 'block', cellContent: 'paragraph+', cellAttributes: {} }),
    // El índice: no se escribe, se arma solo con los títulos.
    toc: {
      group: 'block',
      atom: true,
      selectable: true,
      parseDOM: [{ tag: 'div[data-toc]' }],
      toDOM: () => ['div', { 'data-toc': '', class: 'wiki-toc' }],
    },
    text: { group: 'inline' },
    // Una nota al pie: en el texto solo se ve su número.
    footnote: {
      group: 'inline',
      inline: true,
      atom: true,
      attrs: { text: { default: '' } },
      parseDOM: [
        { tag: 'sup[data-note]', getAttrs: (dom) => ({ text: dom.getAttribute('data-note') ?? '' }) },
      ],
      toDOM: (node) => [
        'sup',
        { class: 'wiki-note', 'data-note': node.attrs.text, title: node.attrs.text },
      ],
    },
    hard_break: {
      group: 'inline',
      inline: true,
      selectable: false,
      parseDOM: [{ tag: 'br' }],
      toDOM: () => ['br'],
    },
  },
  marks: {
    link: {
      attrs: { href: {} },
      inclusive: false,
      excludes: 'link wikilink',
      parseDOM: [{ tag: 'a[href]', getAttrs: (dom) => web(dom.getAttribute('href')) }],
      toDOM: (mark) => ['a', { href: mark.attrs.href, rel: 'noopener' }, 0],
    },
    wikilink: {
      attrs: { title: {} },
      inclusive: false,
      excludes: 'link wikilink',
      parseDOM: [
        {
          tag: 'span[data-wiki]',
          getAttrs: (dom) => ({ title: dom.getAttribute('data-wiki') ?? '' }),
        },
      ],
      toDOM: (mark) => ['span', { class: 'wikilink', 'data-wiki': mark.attrs.title }, 0],
    },
    strong: {
      parseDOM: [
        { tag: 'strong' },
        // Hay programas que envuelven todo en un `<b>` que no pone negrita.
        { tag: 'b', getAttrs: (dom) => dom.style.fontWeight !== 'normal' && null },
        { style: 'font-weight=400', clearMark: (mark) => mark.type.name === 'strong' },
        {
          style: 'font-weight',
          getAttrs: (value) => /^(bold(er)?|[5-9]\d{2,})$/.test(value) && null,
        },
      ],
      toDOM: () => ['strong', 0],
    },
    em: {
      parseDOM: [
        { tag: 'i' },
        { tag: 'em' },
        { style: 'font-style=italic' },
        { style: 'font-style=normal', clearMark: (mark) => mark.type.name === 'em' },
      ],
      toDOM: () => ['em', 0],
    },
    under: {
      parseDOM: [
        { tag: 'u' },
        { style: 'text-decoration', getAttrs: (value) => value.includes('underline') && null },
        { style: 'text-decoration-line', getAttrs: (value) => value.includes('underline') && null },
      ],
      toDOM: () => ['u', 0],
    },
    strike: {
      parseDOM: [
        { tag: 's' },
        { tag: 'del' },
        { tag: 'strike' },
        { style: 'text-decoration', getAttrs: (value) => value.includes('line-through') && null },
        {
          style: 'text-decoration-line',
          getAttrs: (value) => value.includes('line-through') && null,
        },
      ],
      toDOM: () => ['s', 0],
    },
    mark: {
      attrs: { color: { default: null } },
      parseDOM: [
        {
          tag: 'mark',
          getAttrs: (dom) => {
            const color = dom.getAttribute('data-color') ?? '';
            return { color: HEX.test(color) ? color : null };
          },
        },
      ],
      toDOM: (mark) =>
        mark.attrs.color
          ? ['mark', { 'data-color': mark.attrs.color, style: `--hl: ${mark.attrs.color}` }, 0]
          : ['mark', 0],
    },
    // Colores, tamaños y tipos de letra solo se leen de lo copiado aquí
    // mismo: los de otro programa no casan con el fondo de la app.
    color: {
      attrs: { color: {} },
      parseDOM: [
        {
          tag: 'span[data-color]',
          getAttrs: (dom) => {
            const color = dom.getAttribute('data-color') ?? '';
            return HEX.test(color) ? { color } : false;
          },
        },
      ],
      toDOM: (mark) => [
        'span',
        { 'data-color': mark.attrs.color, style: `color: ${mark.attrs.color}` },
        0,
      ],
    },
    size: {
      attrs: { px: {} },
      parseDOM: [
        {
          tag: 'span[data-size]',
          getAttrs: (dom) => {
            const px = Number(dom.getAttribute('data-size'));
            return px >= 8 && px <= 72 ? { px } : false;
          },
        },
      ],
      toDOM: (mark) => [
        'span',
        { 'data-size': mark.attrs.px, style: `font-size: ${mark.attrs.px}px` },
        0,
      ],
    },
    font: {
      attrs: { id: {} },
      parseDOM: [
        {
          tag: 'span[data-font]',
          getAttrs: (dom) => {
            const id = dom.getAttribute('data-font') ?? '';
            return id in FONTS ? { id } : false;
          },
        },
      ],
      toDOM: (mark) => [
        'span',
        { 'data-font': mark.attrs.id, style: `font-family: ${FONTS[mark.attrs.id]}` },
        0,
      ],
    },
    sub: { excludes: 'sub sup', parseDOM: [{ tag: 'sub' }], toDOM: () => ['sub', 0] },
    sup: {
      excludes: 'sub sup',
      parseDOM: [{ tag: 'sup:not([data-note])' }],
      toDOM: () => ['sup', 0],
    },
    code: {
      excludes: '_',
      parseDOM: [{ tag: 'code' }],
      toDOM: () => ['code', 0],
    },
  },
});

const N = schema.nodes;
const M = schema.marks;
const LISTS = { bullet: N.bullet_list, ordered: N.ordered_list, task: N.task_list } as const;
const FLAGS = ['strong', 'em', 'under', 'strike'] as const;
export type ListStyle = keyof typeof LISTS;

// ── Del texto guardado al documento, y de vuelta ───────────────────────

function inlineNodes(spans: Span[], breaks: boolean): Node[] {
  const out: Node[] = [];
  for (const span of spans) {
    if (span.note !== undefined) {
      out.push(N.footnote.create({ text: span.note }));
      continue;
    }
    const marks: Mark[] = [];
    if (span.code) marks.push(M.code.create());
    else {
      for (const flag of FLAGS) if (span[flag]) marks.push(M[flag].create());
      if (span.mark || span.bg) marks.push(M.mark.create({ color: span.bg ?? null }));
      if (span.color) marks.push(M.color.create({ color: span.color }));
      if (span.size) marks.push(M.size.create({ px: span.size }));
      if (span.font) marks.push(M.font.create({ id: span.font }));
      if (span.pos) marks.push(M[span.pos].create());
      if (span.url !== undefined) marks.push(M.link.create({ href: span.url }));
      else if (span.wiki !== undefined) marks.push(M.wikilink.create({ title: span.wiki }));
    }
    const rows = breaks ? span.text.split('\n') : [span.text.replace(/\n/g, ' ')];
    rows.forEach((row, i) => {
      if (i > 0) out.push(N.hard_break.create());
      if (row !== '') out.push(schema.text(row, marks));
    });
  }
  return out;
}

const placeOf = (target: Para) => ({ align: target.align ?? null, lh: target.lh ?? null });
const para = (target: Para, breaks = true) =>
  N.paragraph.create(placeOf(target), inlineNodes(target.spans, breaks));

function listNode(list: List): Node {
  return LISTS[list.style].create(
    null,
    list.items.map((item) =>
      N.list_item.create({ checked: item.checked }, [
        para(item, false),
        ...item.lists.map(listNode),
      ]),
    ),
  );
}

/** El documento que se edita, a partir del texto guardado. */
export function toDoc(text: string, tail = true): Node {
  const out: Node[] = [];
  for (const block of blocks(text)) {
    if (block.kind === 'heading') {
      out.push(
        N.heading.create(
          { level: block.level, ...placeOf(block) },
          inlineNodes(block.spans, false),
        ),
      );
    } else if (block.kind === 'para') out.push(para(block));
    else if (block.kind === 'list') out.push(listNode(block));
    else if (block.kind === 'quote') {
      if (block.paras.length > 0) {
        out.push(N.blockquote.create(null, block.paras.map((target) => para(target))));
      }
    } else if (block.kind === 'code') {
      out.push(N.code_block.create(null, block.text ? schema.text(block.text) : null));
    } else if (block.kind === 'rule') out.push(N.horizontal_rule.create());
    else if (block.kind === 'toc') out.push(N.toc.create());
    else {
      out.push(
        N.table.create(
          null,
          block.rows.map((row) =>
            N.table_row.create(
              null,
              row.map((cell) =>
                N.table_cell.create(
                  { colspan: cell.colspan, rowspan: cell.rowspan },
                  para(cell, false),
                ),
              ),
            ),
          ),
        ),
      );
    }
  }
  const last = out.at(-1);
  const closed = last && !last.isTextblock && !last.type.spec.group?.includes('list');
  if (!last || (tail && closed && last.type !== N.blockquote)) out.push(N.paragraph.create());
  return N.doc.create(null, out);
}

function spansOf(node: Node): Span[] {
  const out: Span[] = [];
  node.forEach((child) => {
    if (child.type === N.footnote) return void out.push({ text: '', note: child.attrs.text });
    const span: Span = { text: child.isText ? (child.text ?? '') : '\n' };
    if (child.isText) {
      for (const mark of child.marks) {
        if (mark.type === M.code) span.code = true;
        else if (mark.type === M.link) span.url = mark.attrs.href;
        else if (mark.type === M.wikilink) span.wiki = mark.attrs.title;
        else if (mark.type === M.color) span.color = mark.attrs.color;
        else if (mark.type === M.size) span.size = mark.attrs.px;
        else if (mark.type === M.font) span.font = mark.attrs.id;
        else if (mark.type === M.sub) span.pos = 'sub';
        else if (mark.type === M.sup) span.pos = 'sup';
        else if (mark.type === M.mark) {
          if (mark.attrs.color) span.bg = mark.attrs.color;
          else span.mark = true;
        } else span[mark.type.name as (typeof FLAGS)[number]] = true;
      }
    }
    const last = out.at(-1);
    if (last && same(last, span)) last.text += span.text;
    else out.push(span);
  });
  return out;
}

function paraOf(node: Node): Para {
  const out: Para = { spans: spansOf(node) };
  if (node.attrs.align) out.align = node.attrs.align as Align;
  if (node.attrs.lh) out.lh = node.attrs.lh as number;
  return out;
}

function listOf(node: Node): List {
  const style = node.type === N.ordered_list ? 'ordered' : node.type === N.task_list ? 'task' : 'bullet';
  const list: List = { kind: 'list', style, items: [] };
  node.forEach((item) => {
    const lists: List[] = [];
    let spans: Span[] = [];
    item.forEach((child, _, i) => {
      if (i === 0) spans = spansOf(child);
      else lists.push(listOf(child));
    });
    list.items.push({ spans, checked: style === 'task' && !!item.attrs.checked, lists });
  });
  return list;
}

function blocksOf(content: Fragment): Block[] {
  const out: Block[] = [];
  let loose: Node[] = [];
  const flush = () => {
    if (loose.length > 0) out.push({ kind: 'para', spans: spansOf(N.paragraph.create(null, loose)) });
    loose = [];
  };
  content.forEach((node) => {
    // Al copiar un trozo de una línea no hay bloque alrededor.
    if (node.isInline) return void loose.push(node);
    flush();
    if (node.type === N.paragraph) {
      if (node.content.size > 0) out.push({ kind: 'para', ...paraOf(node) });
    } else if (node.type === N.heading) {
      out.push({ kind: 'heading', level: node.attrs.level, ...paraOf(node) });
    } else if (node.type === N.blockquote) {
      const paras: Para[] = [];
      node.forEach((child) => void paras.push(paraOf(child)));
      out.push({ kind: 'quote', paras });
    } else if (node.type === N.code_block) out.push({ kind: 'code', text: node.textContent });
    else if (node.type === N.horizontal_rule) out.push({ kind: 'rule' });
    else if (node.type === N.toc) out.push({ kind: 'toc' });
    else if (node.type === N.table) {
      const rows: Cell[][] = [];
      node.forEach((row) => {
        const cells: Cell[] = [];
        row.forEach((cell) => {
          // Varios párrafos en una celda se guardan seguidos.
          const spans: Span[] = [];
          cell.forEach((child, _, i) => {
            if (i > 0 && spans.length > 0) spans.push({ text: ' ' });
            spans.push(...spansOf(child));
          });
          const first = cell.firstChild ? paraOf(cell.firstChild) : { spans: [] };
          cells.push({
            ...first,
            spans,
            colspan: cell.attrs.colspan ?? 1,
            rowspan: cell.attrs.rowspan ?? 1,
          });
        });
        rows.push(cells);
      });
      out.push({ kind: 'table', rows });
    } else if (node.type.spec.group?.includes('list')) out.push(listOf(node));
    else out.push(...blocksOf(node.content));
  });
  flush();
  return out;
}

/** El texto que se guarda, a partir del documento. */
export const fromDoc = (doc: Node): string => source(blocksOf(doc.content));

// ── Órdenes ────────────────────────────────────────────────────────────

/** El tramo seguido con la misma marca alrededor de un punto. */
function markRange($pos: ResolvedPos, type: MarkType): { from: number; to: number; mark: Mark } | null {
  const parent = $pos.parent;
  const at = $pos.parentOffset;
  let found: { from: number; to: number; mark: Mark } | null = null;
  let run: { from: number; to: number; mark: Mark } | null = null;
  parent.forEach((child, offset) => {
    const mark = type.isInSet(child.marks);
    if (mark && run && run.mark.eq(mark) && run.to === offset) run.to = offset + child.nodeSize;
    else run = mark ? { from: offset, to: offset + child.nodeSize, mark } : null;
    if (run && run.from <= at && at <= run.to) found = run;
  });
  if (!found) return null;
  const hit = found as { from: number; to: number; mark: Mark };
  return { from: $pos.start() + hit.from, to: $pos.start() + hit.to, mark: hit.mark };
}

function hasMark(state: EditorState, type: MarkType): boolean {
  const { from, $from, to, empty } = state.selection;
  if (empty) return !!type.isInSet(state.storedMarks ?? $from.marks());
  return state.doc.rangeHasMark(from, to, type);
}

/** La lista más cercana que envuelve el cursor. */
function listAround(state: EditorState): { node: Node; pos: number } | null {
  const { $from } = state.selection;
  for (let depth = $from.depth; depth > 0; depth--) {
    const node = $from.node(depth);
    if (node.type.spec.group?.includes('list')) return { node, pos: $from.before(depth) };
    if (node.type === N.table_cell || node.type === N.table_header) return null;
  }
  return null;
}

/** Pone o quita una lista, o cambia de tipo la que ya hay. */
export function toggleList(style: ListStyle): Command {
  return (state, dispatch) => {
    const type = LISTS[style];
    const around = listAround(state);
    if (!around) return wrapInList(type)(state, dispatch);
    if (around.node.type === type) return liftListItem(N.list_item)(state, dispatch);
    dispatch?.(state.tr.setNodeMarkup(around.pos, type));
    return true;
  };
}

const toggleBlock =
  (type: NodeType, attrs?: Record<string, unknown>): Command =>
  (state, dispatch) => {
    const { $from } = state.selection;
    const on = $from.parent.type === type && (!attrs || $from.parent.attrs.level === attrs.level);
    return setBlockType(on ? N.paragraph : type, on ? undefined : attrs)(state, dispatch);
  };

export const toggleQuote: Command = (state, dispatch) => {
  const { $from } = state.selection;
  for (let depth = $from.depth; depth > 0; depth--) {
    if ($from.node(depth).type === N.blockquote) return lift(state, dispatch);
  }
  return wrapIn(N.blockquote)(state, dispatch);
};

const inQuote = (state: EditorState) => {
  const { $from } = state.selection;
  for (let depth = $from.depth; depth > 0; depth--) {
    if ($from.node(depth).type === N.blockquote) return true;
  }
  return false;
};

/** Mete un bloque (línea, índice) debajo del párrafo donde está el cursor. */
function insertBlock(make: () => Node): Command {
  return (state, dispatch) => {
    const { $from } = state.selection;
    if ($from.depth !== 1 || isInTable(state)) return false;
    if (dispatch) {
      // En un párrafo vacío ocupa su sitio; si no, va debajo.
      const empty = $from.parent.type === N.paragraph && $from.parent.content.size === 0;
      const at = empty ? $from.before(1) : $from.after(1);
      const node = make();
      const tr = empty
        ? state.tr.replaceWith(at, $from.after(1), [node, N.paragraph.create()])
        : state.tr.insert(at, [node, N.paragraph.create()]);
      const inside = node.type === N.table ? at + 4 : at + node.nodeSize + 1;
      dispatch(tr.setSelection(TextSelection.create(tr.doc, inside)).scrollIntoView());
    }
    return true;
  };
}

const insertTable = (rows: number, columns: number): Command =>
  insertBlock(() =>
    N.table.create(
      null,
      Array.from({ length: rows }, () =>
        N.table_row.create(
          null,
          Array.from({ length: columns }, () => N.table_cell.createAndFill()!),
        ),
      ),
    ),
  );

/** Marca o desmarca la casilla donde está el cursor. */
const toggleTask: Command = (state, dispatch) => {
  const around = listAround(state);
  if (!around || around.node.type !== N.task_list) return false;
  const { $from } = state.selection;
  for (let depth = $from.depth; depth > 0; depth--) {
    const node = $from.node(depth);
    if (node.type !== N.list_item) continue;
    dispatch?.(state.tr.setNodeMarkup($from.before(depth), null, { checked: !node.attrs.checked }));
    return true;
  }
  return false;
};

const hardBreak: Command = chainCommands(exitCode, (state, dispatch) => {
  dispatch?.(state.tr.replaceSelectionWith(N.hard_break.create()).scrollIntoView());
  return true;
});

/** Pone un enlace (a una dirección o a otro artículo) en lo seleccionado. */
function setLink(mark: Mark, fallback: string): Command {
  return (state, dispatch) => {
    const { from, to, empty, $from } = state.selection;
    if ($from.parent.type.spec.code) return false;
    if (!dispatch) return true;
    const tr = state.tr;
    const around = empty ? (markRange($from, M.link) ?? markRange($from, M.wikilink)) : null;
    if (around) tr.removeMark(around.from, around.to, around.mark.type).addMark(around.from, around.to, mark);
    else if (empty) {
      const marks = (state.storedMarks ?? $from.marks()).filter((m) => m.type !== M.code);
      tr.insert(from, schema.text(fallback, mark.addToSet(marks)));
    } else tr.addMark(from, to, mark);
    dispatch(tr.scrollIntoView());
    return true;
  };
}

const unlink: Command = (state, dispatch) => {
  const { from, to, empty, $from } = state.selection;
  const around = empty ? (markRange($from, M.link) ?? markRange($from, M.wikilink)) : null;
  if (empty && !around) return false;
  const range = around ?? { from, to };
  dispatch?.(state.tr.removeMark(range.from, range.to, M.link).removeMark(range.from, range.to, M.wikilink));
  return true;
};

/** Pone una marca con sus datos (un color, un tamaño) o la quita con `null`. */
function setMark(type: MarkType, attrs: Record<string, unknown> | null): Command {
  return (state, dispatch) => {
    const { from, to, empty, $from } = state.selection;
    if ($from.parent.type.spec.code) return false;
    if (dispatch) {
      const tr = state.tr;
      if (empty) {
        if (attrs) tr.addStoredMark(type.create(attrs));
        else tr.removeStoredMark(type);
      } else {
        tr.removeMark(from, to, type);
        if (attrs) tr.addMark(from, to, type.create(attrs));
      }
      dispatch(tr);
    }
    return true;
  };
}

/** Cambia cómo se colocan los párrafos y títulos de la selección. */
function setPlace(attrs: { align?: Align | null; lh?: number | null }): Command {
  return (state, dispatch) => {
    const { from, to } = state.selection;
    const tr = state.tr;
    let any = false;
    state.doc.nodesBetween(from, to, (node, pos) => {
      if (node.type !== N.paragraph && node.type !== N.heading) return;
      any = true;
      tr.setNodeMarkup(pos, null, { ...node.attrs, ...attrs });
    });
    if (any) dispatch?.(tr);
    return any;
  };
}

const KEEP = [M.link, M.wikilink];

/** Deja el texto sin formato: ni marcas, ni títulos, ni alineación. */
const clearFormat: Command = (state, dispatch) => {
  const { $from, $to, empty } = state.selection;
  if ($from.parent.type.spec.code) return false;
  if (dispatch) {
    // Sin selección, vale para el párrafo entero.
    const from = empty ? $from.start() : $from.pos;
    const to = empty ? $from.end() : $to.pos;
    const tr = state.tr;
    for (const type of Object.values(M)) {
      if (!KEEP.includes(type)) tr.removeMark(from, to, type);
    }
    state.doc.nodesBetween(from, to, (node, pos) => {
      if (node.type !== N.paragraph && node.type !== N.heading) return;
      tr.setNodeMarkup(pos, N.paragraph, { align: null, lh: null });
    });
    tr.setStoredMarks([]);
    dispatch(tr);
  }
  return true;
};

export type Case = 'upper' | 'lower' | 'title' | 'sentence';
const CASES: Record<Case, (text: string, first: boolean) => string> = {
  upper: (text) => text.toLocaleUpperCase(),
  lower: (text) => text.toLocaleLowerCase(),
  title: (text) =>
    text.toLocaleLowerCase().replace(/(^|[^\p{L}\p{N}'’])(\p{L})/gu, (_, a, b) => a + b.toLocaleUpperCase()),
  sentence: (text, first) =>
    text
      .toLocaleLowerCase()
      .replace(first ? /(^\s*|[.!?¿¡]\s+)(\p{L})/gu : /([.!?¿¡]\s+)(\p{L})/gu, (_, a, b) => a + b.toLocaleUpperCase()),
};

/** Pasa lo seleccionado a mayúsculas, minúsculas… sin tocar su formato. */
function changeCase(kind: Case): Command {
  return (state, dispatch) => {
    const { from, to, empty } = state.selection;
    if (empty) return false;
    if (dispatch) {
      const found: { pos: number; node: Node; first: boolean }[] = [];
      state.doc.nodesBetween(from, to, (node, pos, parent, index) => {
        if (node.isText && !parent?.type.spec.code) {
          found.push({ pos, node, first: index === 0 || pos <= from });
        }
      });
      const tr = state.tr;
      // De atrás adelante: un cambio no mueve lo que queda por cambiar.
      for (const { pos, node, first } of found.reverse()) {
        const start = Math.max(from, pos);
        const end = Math.min(to, pos + node.nodeSize);
        const text = node.text!.slice(start - pos, end - pos);
        const next = CASES[kind](text, first);
        if (next !== text) tr.replaceWith(start, end, schema.text(next, node.marks));
      }
      dispatch(tr.setSelection(TextSelection.create(tr.doc, tr.mapping.map(from, -1), tr.mapping.map(to))));
    }
    return true;
  };
}

function insertText(text: string): Command {
  return (state, dispatch) => {
    dispatch?.(state.tr.insertText(text).scrollIntoView());
    return true;
  };
}

/** Pone una nota al pie tras el cursor, o cambia la que está elegida. */
function setNote(text: string): Command {
  return (state, dispatch) => {
    const { selection } = state;
    if (selection.$from.parent.type.spec.code) return false;
    if (dispatch) {
      const chosen = selection instanceof NodeSelection && selection.node.type === N.footnote;
      const tr = chosen
        ? state.tr.setNodeMarkup(selection.from, null, { text })
        : state.tr.insert(selection.to, N.footnote.create({ text }));
      if (!chosen) tr.setSelection(TextSelection.create(tr.doc, selection.to + 1));
      dispatch(tr.scrollIntoView());
    }
    return true;
  };
}

// Copiar formato: el de un sitio se lleva a otro.
export const formatAt = (state: EditorState): readonly Mark[] => {
  const { from, to, empty, $from } = state.selection;
  if (empty) return state.storedMarks ?? $from.marks();
  let marks: readonly Mark[] | null = null;
  state.doc.nodesBetween(from, to, (node) => {
    if (marks === null && node.isText) marks = node.marks;
  });
  return (marks ?? []) as readonly Mark[];
};

export function paintFormat(marks: readonly Mark[]): Command {
  return (state, dispatch) => {
    const { from, to, empty } = state.selection;
    if (empty) return false;
    if (dispatch) {
      const tr = state.tr;
      for (const type of Object.values(M)) {
        if (!KEEP.includes(type)) tr.removeMark(from, to, type);
      }
      for (const mark of marks) if (!KEEP.includes(mark.type)) tr.addMark(from, to, mark);
      dispatch(tr);
    }
    return true;
  };
}

export type StyleKind = 'p' | 'h1' | 'h2' | 'h3' | 'quote' | 'code';

/** Aplica un estilo de la galería al párrafo donde está el cursor. */
export function applyStyle(view: EditorView, kind: StyleKind) {
  if (inQuote(view.state) && kind !== 'quote') lift(view.state, view.dispatch);
  if (kind === 'quote') {
    setBlockType(N.paragraph)(view.state, view.dispatch);
    if (!inQuote(view.state)) wrapIn(N.blockquote)(view.state, view.dispatch);
  } else if (kind === 'code') setBlockType(N.code_block)(view.state, view.dispatch);
  else if (kind === 'p') setBlockType(N.paragraph)(view.state, view.dispatch);
  else setBlockType(N.heading, { level: Number(kind[1]) })(view.state, view.dispatch);
}

export const commands = {
  strong: toggleMark(M.strong),
  em: toggleMark(M.em),
  under: toggleMark(M.under),
  strike: toggleMark(M.strike),
  code: toggleMark(M.code),
  sub: toggleMark(M.sub),
  sup: toggleMark(M.sup),
  mark: toggleMark(M.mark),
  /** `''` es el amarillo de siempre; `null` lo quita. */
  highlight: (color: string | null) => setMark(M.mark, color === null ? null : { color: color || null }),
  color: (color: string | null) => setMark(M.color, color ? { color } : null),
  size: (px: number | null) => setMark(M.size, px ? { px } : null),
  font: (id: string | null) => setMark(M.font, id ? { id } : null),
  clear: clearFormat,
  changeCase,
  bullet: toggleList('bullet'),
  ordered: toggleList('ordered'),
  task: toggleList('task'),
  indent: sinkListItem(N.list_item),
  outdent: liftListItem(N.list_item),
  align: (align: Align | null) => setPlace({ align }),
  lineHeight: (lh: number | null) => setPlace({ lh }),
  rule: insertBlock(() => N.horizontal_rule.create()),
  toc: insertBlock(() => N.toc.create()),
  table: insertTable,
  addRowBefore,
  addRowAfter,
  addColumnBefore,
  addColumnAfter,
  deleteRow,
  deleteColumn,
  deleteTable,
  mergeCells,
  splitCell,
  link: (href: string) => setLink(M.link.create({ href }), href),
  wikilink: (title: string) => setLink(M.wikilink.create({ title }), title),
  unlink,
  note: setNote,
  insertText,
  undo,
  redo,
} as const;

// ── Buscar y reemplazar ────────────────────────────────────────────────

export interface Hit {
  from: number;
  to: number;
}
export interface Find {
  query: string;
  /** Distingue mayúsculas de minúsculas. */
  exact: boolean;
  hits: Hit[];
  /** La coincidencia en la que se está; -1 si no hay ninguna. */
  at: number;
}
const findKey = new PluginKey<Find>('buscar');
const NO_FIND: Find = { query: '', exact: false, hits: [], at: -1 };

function hitsOf(doc: Node, query: string, exact: boolean): Hit[] {
  const out: Hit[] = [];
  if (query === '') return out;
  const needle = exact ? query : query.toLocaleLowerCase();
  doc.descendants((node, pos) => {
    if (!node.isTextblock) return true;
    // Cada cosa que no es texto ocupa un sitio, para que las cuentas casen.
    const raw = node.textBetween(0, node.content.size, undefined, '￼');
    const text = exact ? raw : raw.toLocaleLowerCase();
    if (text.length !== raw.length) return false;
    for (let i = text.indexOf(needle); i >= 0; i = text.indexOf(needle, i + needle.length)) {
      out.push({ from: pos + 1 + i, to: pos + 1 + i + needle.length });
    }
    return false;
  });
  return out;
}

function findPlugin(): Plugin<Find> {
  return new Plugin<Find>({
    key: findKey,
    state: {
      init: () => NO_FIND,
      apply(tr, prev) {
        const meta = tr.getMeta(findKey) as Partial<Find> | undefined;
        if (!meta && !tr.docChanged) return prev;
        const next = { ...prev, ...meta };
        if (tr.docChanged || meta?.query !== undefined || meta?.exact !== undefined) {
          next.hits = hitsOf(tr.doc, next.query, next.exact);
        }
        next.at = next.hits.length === 0 ? -1 : Math.min(Math.max(next.at, 0), next.hits.length - 1);
        return next;
      },
    },
    props: {
      decorations(state) {
        const find = findKey.getState(state)!;
        if (find.hits.length === 0) return null;
        return DecorationSet.create(
          state.doc,
          find.hits.map((hit, i) =>
            Decoration.inline(hit.from, hit.to, { class: i === find.at ? 'find-hit current' : 'find-hit' }),
          ),
        );
      },
    },
  });
}

export const findOf = (state: EditorState): Find => findKey.getState(state) ?? NO_FIND;

/** Lleva la vista a la coincidencia actual sin quitarle el foco a nadie. */
function showHit(tr: Transaction, find: Find): Transaction {
  const hit = find.hits[find.at];
  if (!hit) return tr;
  return tr.setSelection(TextSelection.create(tr.doc, hit.from, hit.to)).scrollIntoView();
}

export const finder = {
  /** Busca un texto; se coloca en la primera coincidencia desde el cursor. */
  search(query: string, exact: boolean): Command {
    return (state, dispatch) => {
      const hits = hitsOf(state.doc, query, exact);
      const after = hits.findIndex((hit) => hit.from >= state.selection.from);
      const find: Find = { query, exact, hits, at: hits.length === 0 ? -1 : Math.max(after, 0) };
      dispatch?.(showHit(state.tr.setMeta(findKey, find), find));
      return true;
    };
  },
  step(by: 1 | -1): Command {
    return (state, dispatch) => {
      const find = findOf(state);
      if (find.hits.length === 0) return false;
      const at = (find.at + by + find.hits.length) % find.hits.length;
      dispatch?.(showHit(state.tr.setMeta(findKey, { at }), { ...find, at }));
      return true;
    };
  },
  replace(text: string): Command {
    return (state, dispatch) => {
      const find = findOf(state);
      const hit = find.hits[find.at];
      if (!hit) return false;
      if (dispatch) {
        const tr = text === '' ? state.tr.delete(hit.from, hit.to) : state.tr.insertText(text, hit.from, hit.to);
        const hits = hitsOf(tr.doc, find.query, find.exact);
        // La siguiente es la primera que empieza después de lo recién puesto.
        const after = hits.findIndex((next) => next.from >= hit.from + text.length);
        const at = hits.length === 0 ? -1 : Math.max(after, 0);
        dispatch(showHit(tr.setMeta(findKey, { at }), { ...find, hits, at }));
      }
      return true;
    };
  },
  replaceAll(text: string): Command {
    return (state, dispatch) => {
      const find = findOf(state);
      if (find.hits.length === 0) return false;
      if (dispatch) {
        const tr = state.tr;
        for (const hit of [...find.hits].reverse()) {
          if (text === '') tr.delete(hit.from, hit.to);
          else tr.insertText(text, hit.from, hit.to);
        }
        dispatch(tr);
      }
      return true;
    };
  },
  clear: ((state, dispatch) => {
    dispatch?.(state.tr.setMeta(findKey, NO_FIND));
    return true;
  }) as Command,
};

// ── Lo que la interfaz necesita saber ──────────────────────────────────

export interface Heading {
  level: number;
  text: string;
  pos: number;
}

/** Los títulos del artículo, en orden. */
export function outlineOf(doc: Node): Heading[] {
  const out: Heading[] = [];
  doc.forEach((node, pos) => {
    if (node.type === N.heading && node.textContent.trim() !== '') {
      out.push({ level: node.attrs.level, text: node.textContent.trim(), pos });
    }
  });
  return out;
}

/** Lo que la cinta necesita saber de dónde está el cursor. */
export interface Shape {
  style: StyleKind;
  strong: boolean;
  em: boolean;
  under: boolean;
  strike: boolean;
  code: boolean;
  sub: boolean;
  sup: boolean;
  /** `null`: sin resaltar; `''`: el amarillo de siempre; si no, su color. */
  highlight: string | null;
  color: string | null;
  size: number | null;
  font: string | null;
  align: Align | null;
  lh: number | null;
  list: ListStyle | null;
  table: boolean;
  canMerge: boolean;
  canSplit: boolean;
  /** Dentro de un bloque de código no hay formato que poner. */
  plain: boolean;
  /** El enlace sobre el que está el cursor, si lo hay. */
  link: string | null;
  wikilink: string | null;
  /** La nota al pie elegida, si lo está. */
  note: string | null;
  /** El texto seleccionado. */
  selected: string;
  hasSelection: boolean;
  canIndent: boolean;
  canOutdent: boolean;
  canInsert: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** Todo el texto, para contarlo. */
  text: string;
  paragraphs: number;
  /** Las notas al pie, en el orden en que salen. */
  notes: string[];
  outline: Heading[];
  /** El título bajo el que está el cursor: su sitio en `outline`. */
  section: number;
  find: Find;
}

export function shapeOf(state: EditorState): Shape {
  const { $from, from, to, empty } = state.selection;
  const parent = $from.parent;
  const around = listAround(state);
  // La marca del cursor o, con selección, la del primer texto que abarca.
  const marks = formatAt(state);
  const mark = (type: MarkType) => type.isInSet(marks);
  const chosen = state.selection instanceof NodeSelection ? state.selection.node : null;
  const outline = outlineOf(state.doc);
  let paragraphs = 0;
  const notes: string[] = [];
  state.doc.descendants((node) => {
    if (node.isTextblock && node.content.size > 0) paragraphs++;
    if (node.type === N.footnote) notes.push(node.attrs.text as string);
    return true;
  });
  const top = $from.depth > 0 ? $from.before(1) : from;
  return {
    style:
      parent.type === N.heading
        ? (`h${parent.attrs.level}` as StyleKind)
        : parent.type === N.code_block
          ? 'code'
          : inQuote(state)
            ? 'quote'
            : 'p',
    strong: hasMark(state, M.strong),
    em: hasMark(state, M.em),
    under: hasMark(state, M.under),
    strike: hasMark(state, M.strike),
    code: hasMark(state, M.code),
    sub: hasMark(state, M.sub),
    sup: hasMark(state, M.sup),
    highlight: mark(M.mark) ? ((mark(M.mark)!.attrs.color as string | null) ?? '') : null,
    color: (mark(M.color)?.attrs.color as string | undefined) ?? null,
    size: (mark(M.size)?.attrs.px as number | undefined) ?? null,
    font: (mark(M.font)?.attrs.id as string | undefined) ?? null,
    align: parent.isTextblock ? ((parent.attrs.align as Align | null) ?? null) : null,
    lh: parent.isTextblock ? ((parent.attrs.lh as number | null) ?? null) : null,
    list: !around
      ? null
      : around.node.type === N.ordered_list
        ? 'ordered'
        : around.node.type === N.task_list
          ? 'task'
          : 'bullet',
    table: isInTable(state),
    canMerge: mergeCells(state),
    canSplit: splitCell(state),
    plain: !!parent.type.spec.code,
    link: (empty ? markRange($from, M.link)?.mark : mark(M.link))?.attrs.href ?? null,
    wikilink: (empty ? markRange($from, M.wikilink)?.mark : mark(M.wikilink))?.attrs.title ?? null,
    note: chosen?.type === N.footnote ? (chosen.attrs.text as string) : null,
    selected: empty || chosen ? '' : state.doc.textBetween(from, to, ' ').trim(),
    hasSelection: !empty && !chosen,
    canIndent: sinkListItem(N.list_item)(state),
    canOutdent: liftListItem(N.list_item)(state),
    canInsert: $from.depth === 1 && !isInTable(state),
    canUndo: undoDepth(state) > 0,
    canRedo: redoDepth(state) > 0,
    text: state.doc.textBetween(0, state.doc.content.size, '\n', ' '),
    paragraphs,
    notes,
    outline,
    section: outline.filter((heading) => heading.pos <= top).length - 1,
    find: findOf(state),
  };
}

// ── Lo que pasa al escribir ────────────────────────────────────────────

/** `**así**` se vuelve negrita al cerrar la marca, y lo mismo con las demás. */
function markRule(sign: string, type: MarkType): InputRule {
  const s = sign.replace(/[*=]/g, '\\$&');
  const c = `\\${sign[0]}`;
  const pattern = new RegExp(`(^|[^${c}])${s}([^${c}\\s](?:[^${c}]*[^${c}\\s])?)${s}$`);
  return new InputRule(pattern, (state, match, start, end) => {
    const from = start + match[1].length;
    const size = sign.length;
    const tr = state.tr;
    // Lo último tecleado aún no está en el documento.
    tr.delete(end - (size - 1), end);
    tr.delete(from, from + size);
    const to = from + match[2].length;
    if (tr.doc.rangeHasMark(from, to, M.code)) return null;
    tr.addMark(from, to, type.create());
    tr.removeStoredMark(type);
    return tr;
  });
}

const ruleRule = new InputRule(/^---$/, (state, _match, start, end) => {
  const $start = state.doc.resolve(start);
  if ($start.depth !== 1 || $start.parent.type !== N.paragraph) return null;
  if (end !== $start.end()) return null;
  const at = $start.before();
  const tr = state.tr.replaceWith(at, $start.after(), [
    N.horizontal_rule.create(),
    N.paragraph.create(),
  ]);
  return tr.setSelection(TextSelection.create(tr.doc, at + 2));
});

/** Las casillas se marcan pulsando en ellas. */
function taskClicks(): Plugin {
  return new Plugin({
    props: {
      handleDOMEvents: {
        mousedown(view, event) {
          const target = event.target as HTMLElement;
          if (target.tagName !== 'LI' || !target.parentElement?.classList.contains('tasks')) {
            return false;
          }
          const text = target.firstElementChild;
          if (!text || event.clientX >= text.getBoundingClientRect().left) return false;
          const $pos = view.state.doc.resolve(view.posAtDOM(target, 0));
          if ($pos.parent.type !== N.list_item) return false;
          event.preventDefault();
          view.dispatch(
            view.state.tr.setNodeMarkup($pos.before(), null, { checked: !$pos.parent.attrs.checked }),
          );
          return true;
        },
      },
    },
  });
}

/**
 * Tras una tabla, un bloque de código o una línea siempre queda un párrafo
 * donde seguir escribiendo. Si se queda vacío, no se guarda.
 */
function trailingParagraph(): Plugin {
  return new Plugin({
    appendTransaction(_trs, _old, state) {
      const last = state.doc.lastChild;
      if (!last || last.type === N.paragraph || last.type === N.heading) return null;
      if (last.type.spec.group?.includes('list') || last.type === N.blockquote) return null;
      return state.tr.insert(state.doc.content.size, N.paragraph.create());
    },
  });
}

/** El texto de ayuda mientras el artículo está vacío. */
function placeholder(text: string): Plugin {
  return new Plugin({
    props: {
      decorations(state) {
        const first = state.doc.firstChild!;
        if (state.doc.childCount > 1 || first.type !== N.paragraph || first.content.size > 0) {
          return null;
        }
        return DecorationSet.create(state.doc, [
          Decoration.node(0, first.nodeSize, { class: 'is-empty', 'data-placeholder': text }),
        ]);
      },
    },
  });
}

/** El índice, tal como se ve mientras se escribe: con los títulos que haya. */
class TocView implements NodeView {
  dom = document.createElement('div');
  constructor(
    private view: EditorView,
    private all: Set<TocView>,
    private labels: { title: string; empty: string },
  ) {
    this.dom.className = 'wiki-toc';
    this.dom.contentEditable = 'false';
    all.add(this);
    this.fill();
  }
  fill() {
    const title = document.createElement('p');
    title.className = 'toc-title';
    title.textContent = this.labels.title;
    const outline = outlineOf(this.view.state.doc);
    const list = document.createElement(outline.length > 0 ? 'ol' : 'p');
    if (outline.length === 0) {
      list.className = 'toc-empty';
      list.textContent = this.labels.empty;
    }
    for (const heading of outline) {
      const item = document.createElement('li');
      item.className = `lvl${heading.level}`;
      item.textContent = heading.text;
      list.append(item);
    }
    this.dom.replaceChildren(title, list);
  }
  ignoreMutation() {
    return true;
  }
  destroy() {
    this.all.delete(this);
  }
}

export interface EditorOptions {
  text: string;
  placeholder: string;
  tocTitle: string;
  tocEmpty: string;
  spellcheck: () => boolean;
  label: string;
  /** Ctrl+K: abrir el recuadro del enlace. */
  onLink: () => void;
  /** Ctrl+F y Ctrl+H: buscar, y buscar para reemplazar. */
  onFind: (replace: boolean) => void;
  /** Ctrl+Mayús+P: el buscador de órdenes. */
  onPalette: () => void;
  onChange: (state: EditorState, changed: boolean) => void;
}

/** Monta el editor en un elemento de la página. */
export function createEditor(host: HTMLElement, options: EditorOptions): EditorView {
  const item = N.list_item;
  const tocs = new Set<TocView>();
  const state = EditorState.create({
    doc: toDoc(options.text),
    plugins: [
      inputRules({
        rules: [
          textblockTypeInputRule(/^(#{1,3})\s$/, N.heading, (m) => ({ level: m[1].length })),
          wrappingInputRule(/^\s*[-*•]\s$/, N.bullet_list),
          wrappingInputRule(/^\d{1,3}[.)]\s$/, N.ordered_list),
          wrappingInputRule(/^\[[ xX]?\]\s$/, N.task_list),
          wrappingInputRule(/^>\s$/, N.blockquote),
          textblockTypeInputRule(/^```$/, N.code_block),
          ruleRule,
          markRule('**', M.strong),
          markRule('*', M.em),
          markRule('__', M.under),
          markRule('~~', M.strike),
          markRule('==', M.mark),
          markRule('`', M.code),
        ],
      }),
      keymap({
        'Mod-b': commands.strong,
        'Mod-i': commands.em,
        'Mod-u': commands.under,
        'Mod-Shift-x': commands.strike,
        'Mod-Shift-h': commands.mark,
        'Mod-Shift-m': commands.code,
        'Mod-=': commands.sub,
        'Mod-+': commands.sup,
        'Mod-Space': commands.clear,
        'Mod-l': commands.align(null),
        'Mod-e': commands.align('center'),
        'Mod-r': commands.align('right'),
        'Mod-j': commands.align('justify'),
        'Mod-k': () => (options.onLink(), true),
        'Mod-f': () => (options.onFind(false), true),
        'Mod-h': () => (options.onFind(true), true),
        'Mod-Shift-p': () => (options.onPalette(), true),
        'Mod-z': undo,
        'Mod-y': redo,
        'Mod-Shift-z': redo,
        'Mod-Alt-0': setBlockType(N.paragraph),
        'Mod-Alt-1': toggleBlock(N.heading, { level: 1 }),
        'Mod-Alt-2': toggleBlock(N.heading, { level: 2 }),
        'Mod-Alt-3': toggleBlock(N.heading, { level: 3 }),
        'Mod-Shift-7': commands.ordered,
        'Mod-Shift-8': commands.bullet,
        'Mod-Shift-9': commands.task,
        Enter: splitListItem(item),
        'Mod-Enter': chainCommands(toggleTask, hardBreak),
        'Shift-Enter': hardBreak,
        Tab: chainCommands(goToNextCell(1), sinkListItem(item), (state, dispatch) => {
          if (!state.selection.$from.parent.type.spec.code) return false;
          dispatch?.(state.tr.insertText('  '));
          return true;
        }),
        'Shift-Tab': chainCommands(goToNextCell(-1), liftListItem(item)),
        Backspace: undoInputRule,
      }),
      keymap(baseKeymap),
      history(),
      dropCursor({ color: 'var(--accent)', width: 2 }),
      gapCursor(),
      tableEditing(),
      taskClicks(),
      trailingParagraph(),
      findPlugin(),
      placeholder(options.placeholder),
    ],
  });
  const view: EditorView = new EditorView(host, {
    state,
    attributes: () => ({
      class: 'wiki-prose',
      role: 'textbox',
      'aria-multiline': 'true',
      'aria-label': options.label,
      spellcheck: String(options.spellcheck()),
    }),
    nodeViews: {
      toc: (_node, inner) =>
        new TocView(inner, tocs, { title: options.tocTitle, empty: options.tocEmpty }),
    },
    clipboardTextParser: (text) => Slice.maxOpen(toDoc(text, false).content),
    clipboardTextSerializer: (slice) => source(blocksOf(slice.content)),
    handleDOMEvents: {
      // Mientras se escribe, pulsar un enlace no lleva a ningún sitio.
      click: (_view, event) => {
        if ((event.target as HTMLElement).closest('a')) event.preventDefault();
        return false;
      },
    },
    dispatchTransaction(tr) {
      const next = view.state.apply(tr);
      view.updateState(next);
      if (tr.docChanged) for (const toc of tocs) toc.fill();
      options.onChange(next, tr.docChanged);
    },
  });
  return view;
}

/** Lleva el cursor a un título y lo deja a la vista. */
export function goToHeading(view: EditorView, heading: Heading) {
  const at = Math.min(heading.pos + 1, view.state.doc.content.size);
  view.dispatch(view.state.tr.setSelection(TextSelection.create(view.state.doc, at)));
  const dom = view.nodeDOM(heading.pos);
  if (dom instanceof HTMLElement) dom.scrollIntoView({ block: 'start', behavior: 'smooth' });
  view.focus();
}

export type { EditorView };
