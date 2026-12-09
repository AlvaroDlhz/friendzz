// Todo lo que se puede hacer en el editor de la wiki, como órdenes con
// nombre. La cinta, la mini barra y el buscador de órdenes tiran de esta
// misma lista, así que una orden se llama igual y hace lo mismo en todas
// partes.
import type { Command } from 'prosemirror-state';
import { t } from './i18n.svelte';
import { applyStyle, commands, type EditorView, type Shape, type StyleKind } from './wikiEditor';

/** Lo que hace la pantalla y no el documento: abrir recuadros, cambiar la vista. */
export interface Ui {
  link(): void;
  wikilink(): void;
  note(): void;
  find(replace: boolean): void;
  count(): void;
  painter(): void;
  clipboard(action: 'cut' | 'copy'): void;
  date(): void;
  toggle(what: 'nav' | 'focus' | 'marks' | 'spell'): void;
  /** Acerca o aleja un paso; `0` vuelve al tamaño real. */
  zoom(by: number): void;
}

/** Cómo está puesta la pantalla, para pintar encendido lo que lo esté. */
export interface Screen {
  nav: boolean;
  focus: boolean;
  marks: boolean;
  spell: boolean;
  painter: boolean;
}

export interface Ctx {
  view: EditorView;
  ui: Ui;
}

export interface Cmd {
  id: string;
  label: () => string;
  icon: string;
  /** El atajo, con `⇧` donde va la tecla de mayúsculas. */
  keys?: string;
  run: (ctx: Ctx) => void;
  /** Si está puesta donde está el cursor (un botón que se queda hundido). */
  on?: (shape: Shape, screen: Screen) => boolean;
  /** Si ahora no se puede usar. */
  off?: (shape: Shape) => boolean;
}

const pm =
  (command: Command) =>
  ({ view }: Ctx) => {
    command(view.state, view.dispatch);
    view.focus();
  };
const style =
  (kind: StyleKind) =>
  ({ view }: Ctx) => {
    applyStyle(view, kind);
    view.focus();
  };
const plain = (shape: Shape) => shape.plain;
const noTable = (shape: Shape) => !shape.table;

export const COMMANDS: Cmd[] = [
  // Texto
  { id: 'bold', label: () => t('Negrita'), icon: 'bold', keys: 'Ctrl+B', run: pm(commands.strong), on: (s) => s.strong, off: plain },
  { id: 'italic', label: () => t('Cursiva'), icon: 'italic', keys: 'Ctrl+I', run: pm(commands.em), on: (s) => s.em, off: plain },
  { id: 'underline', label: () => t('Subrayado'), icon: 'underline', keys: 'Ctrl+U', run: pm(commands.under), on: (s) => s.under, off: plain },
  { id: 'strike', label: () => t('Tachado'), icon: 'strike', keys: 'Ctrl+⇧+X', run: pm(commands.strike), on: (s) => s.strike, off: plain },
  { id: 'sub', label: () => t('Subíndice'), icon: 'subscript', keys: 'Ctrl+=', run: pm(commands.sub), on: (s) => s.sub, off: plain },
  { id: 'sup', label: () => t('Superíndice'), icon: 'superscript', keys: 'Ctrl++', run: pm(commands.sup), on: (s) => s.sup, off: plain },
  { id: 'code', label: () => t('Código'), icon: 'code', keys: 'Ctrl+⇧+M', run: pm(commands.code), on: (s) => s.code, off: plain },
  { id: 'highlight', label: () => t('Resaltado'), icon: 'highlight', keys: 'Ctrl+⇧+H', run: pm(commands.mark), on: (s) => s.highlight !== null, off: plain },
  { id: 'clear', label: () => t('Borrar formato'), icon: 'eraser', keys: 'Ctrl+Espacio', run: pm(commands.clear), off: plain },
  { id: 'painter', label: () => t('Copiar formato'), icon: 'brush', run: ({ ui }) => ui.painter(), on: (_, screen) => screen.painter, off: plain },
  { id: 'upper', label: () => t('MAYÚSCULAS'), icon: 'case', run: pm(commands.changeCase('upper')), off: (s) => !s.hasSelection },
  { id: 'lower', label: () => t('minúsculas'), icon: 'case', run: pm(commands.changeCase('lower')), off: (s) => !s.hasSelection },
  { id: 'title', label: () => t('Cada Palabra Con Mayúscula'), icon: 'case', run: pm(commands.changeCase('title')), off: (s) => !s.hasSelection },
  { id: 'sentence', label: () => t('Tipo oración.'), icon: 'case', run: pm(commands.changeCase('sentence')), off: (s) => !s.hasSelection },
  // Estilos
  { id: 'style.p', label: () => t('Texto normal'), icon: 'type', keys: 'Ctrl+Alt+0', run: style('p'), on: (s) => s.style === 'p' },
  { id: 'style.h1', label: () => t('Título 1'), icon: 'type', keys: 'Ctrl+Alt+1', run: style('h1'), on: (s) => s.style === 'h1' },
  { id: 'style.h2', label: () => t('Título 2'), icon: 'type', keys: 'Ctrl+Alt+2', run: style('h2'), on: (s) => s.style === 'h2' },
  { id: 'style.h3', label: () => t('Título 3'), icon: 'type', keys: 'Ctrl+Alt+3', run: style('h3'), on: (s) => s.style === 'h3' },
  { id: 'style.quote', label: () => t('Cita'), icon: 'quote', run: style('quote'), on: (s) => s.style === 'quote' },
  { id: 'style.code', label: () => t('Bloque de código'), icon: 'code', run: style('code'), on: (s) => s.style === 'code' },
  // Párrafo
  { id: 'bullet', label: () => t('Lista con puntos'), icon: 'list', keys: 'Ctrl+⇧+8', run: pm(commands.bullet), on: (s) => s.list === 'bullet', off: plain },
  { id: 'ordered', label: () => t('Lista numerada'), icon: 'listOrdered', keys: 'Ctrl+⇧+7', run: pm(commands.ordered), on: (s) => s.list === 'ordered', off: plain },
  { id: 'task', label: () => t('Lista de casillas'), icon: 'listChecks', keys: 'Ctrl+⇧+9', run: pm(commands.task), on: (s) => s.list === 'task', off: plain },
  { id: 'outdent', label: () => t('Quitar sangría'), icon: 'outdent', keys: '⇧+Tab', run: pm(commands.outdent), off: (s) => !s.canOutdent },
  { id: 'indent', label: () => t('Añadir sangría'), icon: 'indent', keys: 'Tab', run: pm(commands.indent), off: (s) => !s.canIndent },
  { id: 'left', label: () => t('Alinear a la izquierda'), icon: 'alignLeft', keys: 'Ctrl+L', run: pm(commands.align(null)), on: (s) => s.align === null, off: plain },
  { id: 'center', label: () => t('Centrar'), icon: 'alignCenter', keys: 'Ctrl+E', run: pm(commands.align('center')), on: (s) => s.align === 'center', off: plain },
  { id: 'right', label: () => t('Alinear a la derecha'), icon: 'alignRight', keys: 'Ctrl+R', run: pm(commands.align('right')), on: (s) => s.align === 'right', off: plain },
  { id: 'justify', label: () => t('Justificar'), icon: 'alignJustify', keys: 'Ctrl+J', run: pm(commands.align('justify')), on: (s) => s.align === 'justify', off: plain },
  // Insertar
  { id: 'table', label: () => t('Tabla'), icon: 'table', run: pm(commands.table(3, 3)), off: (s) => !s.canInsert },
  { id: 'rule', label: () => t('Línea separadora'), icon: 'minus', run: pm(commands.rule), off: (s) => !s.canInsert },
  { id: 'link', label: () => t('Enlace'), icon: 'link', keys: 'Ctrl+K', run: ({ ui }) => ui.link(), on: (s) => s.link !== null, off: plain },
  { id: 'wikilink', label: () => t('Enlace a otro artículo'), icon: 'wiki', run: ({ ui }) => ui.wikilink(), on: (s) => s.wikilink !== null, off: plain },
  { id: 'note', label: () => t('Nota al pie'), icon: 'asterisk', run: ({ ui }) => ui.note(), on: (s) => s.note !== null, off: plain },
  { id: 'toc', label: () => t('Índice'), icon: 'toc', run: pm(commands.toc), off: (s) => !s.canInsert },
  { id: 'date', label: () => t('Fecha de hoy'), icon: 'calendar', run: ({ ui }) => ui.date() },
  // Tabla
  { id: 'rowAbove', label: () => t('Fila encima'), icon: 'plus', run: pm(commands.addRowBefore), off: noTable },
  { id: 'rowBelow', label: () => t('Fila debajo'), icon: 'plus', run: pm(commands.addRowAfter), off: noTable },
  { id: 'colLeft', label: () => t('Columna a la izquierda'), icon: 'plus', run: pm(commands.addColumnBefore), off: noTable },
  { id: 'colRight', label: () => t('Columna a la derecha'), icon: 'plus', run: pm(commands.addColumnAfter), off: noTable },
  { id: 'deleteRow', label: () => t('Quitar fila'), icon: 'minus', run: pm(commands.deleteRow), off: noTable },
  { id: 'deleteCol', label: () => t('Quitar columna'), icon: 'minus', run: pm(commands.deleteColumn), off: noTable },
  { id: 'deleteTable', label: () => t('Quitar tabla'), icon: 'trash', run: pm(commands.deleteTable), off: noTable },
  { id: 'merge', label: () => t('Combinar celdas'), icon: 'merge', run: pm(commands.mergeCells), off: (s) => !s.canMerge },
  { id: 'split', label: () => t('Dividir celda'), icon: 'split', run: pm(commands.splitCell), off: (s) => !s.canSplit },
  // Edición
  { id: 'undo', label: () => t('Deshacer'), icon: 'undo', keys: 'Ctrl+Z', run: pm(commands.undo), off: (s) => !s.canUndo },
  { id: 'redo', label: () => t('Rehacer'), icon: 'redo', keys: 'Ctrl+Y', run: pm(commands.redo), off: (s) => !s.canRedo },
  { id: 'cut', label: () => t('Cortar'), icon: 'scissors', keys: 'Ctrl+X', run: ({ ui }) => ui.clipboard('cut'), off: (s) => !s.hasSelection },
  { id: 'copy', label: () => t('Copiar'), icon: 'copy', keys: 'Ctrl+C', run: ({ ui }) => ui.clipboard('copy'), off: (s) => !s.hasSelection },
  { id: 'find', label: () => t('Buscar'), icon: 'search', keys: 'Ctrl+F', run: ({ ui }) => ui.find(false) },
  { id: 'replace', label: () => t('Reemplazar'), icon: 'replace', keys: 'Ctrl+H', run: ({ ui }) => ui.find(true) },
  // Revisar
  { id: 'spell', label: () => t('Ortografía'), icon: 'spell', run: ({ ui }) => ui.toggle('spell'), on: (_, screen) => screen.spell },
  { id: 'count', label: () => t('Contar palabras'), icon: 'hash', run: ({ ui }) => ui.count() },
  // Vista
  { id: 'nav', label: () => t('Panel de navegación'), icon: 'sidebar', run: ({ ui }) => ui.toggle('nav'), on: (_, screen) => screen.nav },
  { id: 'focus', label: () => t('Modo concentración'), icon: 'maximize', run: ({ ui }) => ui.toggle('focus'), on: (_, screen) => screen.focus },
  { id: 'marks', label: () => t('Marcas de párrafo'), icon: 'pilcrow', run: ({ ui }) => ui.toggle('marks'), on: (_, screen) => screen.marks },
  { id: 'zoomIn', label: () => t('Acercar'), icon: 'plus', run: ({ ui }) => ui.zoom(1) },
  { id: 'zoomOut', label: () => t('Alejar'), icon: 'minus', run: ({ ui }) => ui.zoom(-1) },
  { id: 'zoomReset', label: () => t('Tamaño real'), icon: 'search', run: ({ ui }) => ui.zoom(0) },
];

export const BY_ID = new Map(COMMANDS.map((command) => [command.id, command]));

/** Los colores que se ofrecen para el texto y para resaltar. */
export const COLORS: { value: string; name: () => string }[] = [
  { value: '#f07178', name: () => t('Rojo') },
  { value: '#f29e74', name: () => t('Naranja') },
  { value: '#e3b55f', name: () => t('Amarillo') },
  { value: '#9fd0ab', name: () => t('Verde') },
  { value: '#5ccfe6', name: () => t('Turquesa') },
  { value: '#73b8ff', name: () => t('Azul') },
  { value: '#c3a6ff', name: () => t('Morado') },
  { value: '#f28fb6', name: () => t('Rosa') },
  { value: '#93a0ac', name: () => t('Gris') },
  { value: '#f1f4f7', name: () => t('Blanco') },
];

export const SYMBOLS = '— – … « » “ ” ‘ ’ · • € £ ¥ © ® ™ ° ± × ÷ ≠ ≈ ≤ ≥ ∞ √ µ π Ω → ← ↑ ↓ ↔ ✓ ✗ ★ § ¶ ½ ¼ ¾ ¿ ¡'.split(' ');
