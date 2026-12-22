<script lang="ts">
  // Donde se escribe un artículo de la wiki, montado como un procesador de
  // textos: una cinta con pestañas arriba, la hoja en el centro, los títulos
  // del artículo a un lado y una barra de estado abajo.
  import '../lib/wiki.css';
  import type { Mark } from 'prosemirror-model';
  import type { Command } from 'prosemirror-state';
  import { onMount, tick, untrack, type Snippet } from 'svelte';
  import { fit } from '../lib/fit';
  import { i18n, t, tn } from '../lib/i18n.svelte';
  import { spell } from '../lib/spell.svelte';
  import { FONTS, LINE_HEIGHTS, SIZES, titleKey, words } from '../lib/wiki';
  import { BY_ID, COLORS, COMMANDS, SYMBOLS, type Cmd, type Screen, type Ui } from '../lib/wikiCommands';
  import { tablet } from '../lib/tablet.svelte';
  import {
    commands,
    createEditor,
    finder,
    formatAt,
    fromDoc,
    goToHeading,
    paintFormat,
    shapeOf,
    type EditorView,
    type Shape,
  } from '../lib/wikiEditor';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';

  let {
    value,
    onchange,
    titles,
    limit,
    heading,
    start,
    end,
    notice,
  }: {
    /** El texto con el que empieza. Lo que cambie después no se mira. */
    value: string;
    onchange: (text: string) => void;
    /** Los títulos de los demás artículos, para enlazarlos. */
    titles: string[];
    /** Cuántos caracteres caben en un artículo. */
    limit: number;
    /** El título del artículo, que va en lo alto de la hoja. */
    heading: Snippet;
    /** A los lados de las pestañas, en la misma fila: salir y publicar. */
    start: Snippet;
    end: Snippet;
    /** Un aviso bajo la cinta, si lo hay. */
    notice?: Snippet;
  } = $props();

  // ── La vista: lo que se recuerda de una vez para otra ─────────────────
  const KEY = 'friendzz.wiki.vista';
  const ZOOMS = [0.5, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 2];
  const saved = (() => {
    try {
      return JSON.parse(localStorage.getItem(KEY) ?? '{}') as Record<string, unknown>;
    } catch {
      return {};
    }
  })();
  // En teléfono el índice taparía media hoja: se abre desde «Vista».
  let nav = $state(!tablet.phone && saved.nav !== false);
  let marks = $state(saved.marks === true);
  let zoom = $state(ZOOMS.includes(saved.zoom as number) ? (saved.zoom as number) : 1);
  let focus = $state(false);
  $effect(() => {
    localStorage.setItem(KEY, JSON.stringify({ nav, marks, zoom }));
  });

  // ── El editor ─────────────────────────────────────────────────────────
  let host = $state<HTMLDivElement>();
  let canvas = $state<HTMLDivElement>();
  let view: EditorView | undefined;
  let shape = $state.raw<Shape | null>(null);
  /** Cuánto ocupa el artículo tal como se guarda. */
  let stored = $state(untrack(() => value.length));

  onMount(() => {
    const editor = createEditor(host!, {
      text: untrack(() => value),
      placeholder: t('Escribe aquí lo que sabes…'),
      label: t('Texto del artículo'),
      tocTitle: t('Índice'),
      tocEmpty: t('Aquí saldrán los títulos del artículo.'),
      spellcheck: () => spell.on,
      onLink: () => act('link'),
      onFind: (replace) => ui.find(replace),
      onPalette: () => openPalette(),
      onChange(state, changed) {
        shape = shapeOf(state);
        if (changed) {
          const text = fromDoc(state.doc);
          stored = text.length;
          onchange(text);
        }
        void placeBubble();
      },
    });
    view = editor;
    shape = shapeOf(editor.state);
    return () => editor.destroy();
  });

  // El corrector se puede encender o apagar con el artículo abierto.
  $effect(() => {
    void spell.on;
    view?.setProps({});
  });

  function run(command: Command) {
    if (!view) return;
    command(view.state, view.dispatch);
    view.focus();
  }

  /** Para que pulsar un botón no le quite la selección al texto. */
  const hold = (e: MouseEvent) => e.preventDefault();
  const shift = $derived(t('Mayús'));
  const keysOf = (command: Cmd) => command.keys?.replace('⇧', shift);
  const tip = (command: Cmd) =>
    command.keys ? `${command.label()} (${keysOf(command)})` : command.label();

  // ── Lo que hace la pantalla ───────────────────────────────────────────
  let painter = $state.raw<readonly Mark[] | null>(null);
  let counting = $state(false);
  const screen = $derived<Screen>({
    nav,
    focus,
    marks,
    spell: spell.on,
    painter: painter !== null,
  });

  const ui: Ui = {
    link: () => openPop('link'),
    wikilink: () => openPop('wiki'),
    note: () => openPop('note'),
    find: (replace) => openFind(replace),
    count: () => (counting = true),
    painter() {
      painter = painter ? null : view ? formatAt(view.state) : null;
      view?.focus();
    },
    clipboard(action) {
      view?.focus();
      document.execCommand(action);
    },
    date() {
      const today = new Date().toLocaleDateString(i18n.locale, {
        day: 'numeric',
        month: 'long',
        year: 'numeric',
      });
      run(commands.insertText(today));
    },
    toggle(what) {
      if (what === 'nav') nav = !nav;
      else if (what === 'marks') marks = !marks;
      else if (what === 'focus') focus = !focus;
      else spell.setOn(!spell.on);
      view?.focus();
    },
    zoom(by) {
      const at = ZOOMS.indexOf(zoom);
      zoom = by === 0 ? 1 : ZOOMS[Math.min(ZOOMS.length - 1, Math.max(0, at + by))];
    },
  };

  /** Hace una orden por su nombre: lo mismo desde la cinta que desde el buscador. */
  function act(id: string) {
    const command = BY_ID.get(id);
    if (!command || !view || !shape || command.off?.(shape)) return;
    command.run({ view, ui });
  }

  // ── La cinta ──────────────────────────────────────────────────────────
  type Tab = 'home' | 'insert' | 'table' | 'review' | 'view';
  let tab = $state<Tab>('home');
  const inTable = $derived(shape?.table ?? false);
  $effect(() => {
    // La pestaña de la tabla solo existe con el cursor dentro de una.
    if (!inTable && untrack(() => tab) === 'table') tab = 'home';
  });
  const TABS = $derived<{ id: Tab; label: string }[]>([
    { id: 'home', label: t('Inicio') },
    { id: 'insert', label: t('Insertar') },
    ...(inTable ? [{ id: 'table' as Tab, label: t('Tabla') }] : []),
    { id: 'review', label: t('Revisar') },
    { id: 'view', label: t('Vista') },
  ]);

  const STYLES = ['p', 'h1', 'h2', 'h3', 'quote', 'code'] as const;
  const FONT_NAMES: Record<string, () => string> = {
    serif: () => t('Con remates'),
    mono: () => t('Monoespaciada'),
    narrow: () => t('Estrecha'),
    hand: () => t('Manuscrita'),
  };

  // ── Menús que cuelgan de un botón de la cinta ─────────────────────────
  let menu = $state<{ id: string; x: number; y: number } | null>(null);
  let gridAt = $state({ rows: 0, columns: 0 });

  function openMenu(id: string, e: MouseEvent) {
    if (menu?.id === id) return void (menu = null);
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = { id, x: Math.max(8, Math.min(box.left, window.innerWidth - 268)), y: box.bottom + 4 };
    gridAt = { rows: 0, columns: 0 };
  }

  function pick(command: Command) {
    menu = null;
    run(command);
  }

  // ── Recuadros junto al cursor: enlace, artículo y nota al pie ─────────
  type PopKind = 'link' | 'wiki' | 'note';
  let pop = $state<{ kind: PopKind; x: number; y: number; above: boolean } | null>(null);
  let href = $state('');
  let wikiTitle = $state('');
  let noteText = $state('');
  let field = $state<HTMLInputElement | HTMLTextAreaElement>();

  async function openPop(kind: PopKind) {
    if (!view || !shape || shape.plain) return;
    if (pop?.kind === kind) return closePop();
    if (kind === 'link') {
      href = shape.link ?? (/^(https?:\/\/|www\.)\S+$/i.test(shape.selected) ? shape.selected : '');
    } else if (kind === 'wiki') wikiTitle = shape.wikilink ?? shape.selected.slice(0, 120);
    else noteText = shape.note ?? '';
    const at = view.coordsAtPos(view.state.selection.from);
    const above = at.bottom > window.innerHeight - 260;
    pop = {
      kind,
      x: Math.max(8, Math.min(at.left, window.innerWidth - 368)),
      y: above ? at.top - 8 : at.bottom + 8,
      above,
    };
    menu = null;
    bubble = null;
    await tick();
    field?.focus({ preventScroll: true });
    field?.select();
  }

  function closePop() {
    pop = null;
    view?.focus();
  }

  const address = $derived.by(() => {
    const text = href.trim();
    if (text === '' || /\s/.test(text)) return null;
    return /^https?:\/\//i.test(text) ? text : `https://${text}`;
  });
  const wanted = $derived(wikiTitle.replace(/[[\]|]/g, ' ').replace(/\s+/g, ' ').trim());
  const exists = $derived(titles.some((other) => titleKey(other) === titleKey(wanted)));
  const matches = $derived.by(() => {
    const key = titleKey(wanted);
    return titles
      .filter((other) => titleKey(other).includes(key) && titleKey(other) !== key)
      .slice(0, 6);
  });

  function apply(command: Command) {
    pop = null;
    run(command);
  }

  function submitPop(e: SubmitEvent) {
    e.preventDefault();
    if (pop?.kind === 'link' && address) apply(commands.link(address));
    else if (pop?.kind === 'wiki' && wanted !== '') apply(commands.wikilink(wanted));
    else if (pop?.kind === 'note' && noteText.trim() !== '') apply(commands.note(noteText.trim()));
  }

  // ── La mini barra que sale al seleccionar texto ───────────────────────
  let bubble = $state<{ x: number; y: number } | null>(null);
  let dragging = false;

  async function placeBubble() {
    await tick();
    if (!view || !shape?.hasSelection || shape.plain || dragging || pop || !view.hasFocus()) {
      return void (bubble = null);
    }
    const { from, to } = view.state.selection;
    const start = view.coordsAtPos(from);
    const end = view.coordsAtPos(to);
    const area = canvas!.getBoundingClientRect();
    const sameLine = Math.abs(start.top - end.top) < 4;
    const x = sameLine ? (start.left + end.left) / 2 : start.left + 60;
    const above = start.top - 44 > area.top;
    const y = above ? start.top - 44 : end.bottom + 8;
    if (y < area.top || y > area.bottom - 36) return void (bubble = null);
    bubble = { x: Math.max(area.left + 150, Math.min(x, area.right - 150)), y };
  }

  function pointerDown(e: PointerEvent) {
    const target = e.target as HTMLElement;
    if (!target.closest('.menu, [data-menu]')) menu = null;
    if (pop && !target.closest('.pop')) pop = null;
    if (target.closest('.sheet')) {
      dragging = true;
      bubble = null;
    }
  }

  function pointerUp() {
    if (!dragging) return;
    dragging = false;
    // Con «Copiar formato» puesto, lo que se seleccione lo recibe.
    if (painter && view && !view.state.selection.empty) {
      paintFormat(painter)(view.state, view.dispatch);
      painter = null;
    }
    void placeBubble();
  }

  // ── Buscar y reemplazar ───────────────────────────────────────────────
  let finding = $state<'find' | 'replace' | null>(null);
  let query = $state('');
  let swap = $state('');
  let exact = $state(false);
  let findField = $state<HTMLInputElement>();

  async function openFind(replace: boolean) {
    finding = replace ? 'replace' : 'find';
    if (shape?.hasSelection && !shape.selected.includes('\n')) query = shape.selected.slice(0, 80);
    search();
    await tick();
    findField?.focus();
    findField?.select();
  }

  function search() {
    if (view) finder.search(query, exact)(view.state, view.dispatch);
  }

  function closeFind() {
    finding = null;
    if (view) finder.clear(view.state, view.dispatch);
    view?.focus();
  }

  function findKeys(e: KeyboardEvent) {
    if (e.key === 'Enter' && view) {
      e.preventDefault();
      finder.step(e.shiftKey ? -1 : 1)(view.state, view.dispatch);
    }
  }

  // ── El buscador de órdenes ────────────────────────────────────────────
  let palette = $state(false);
  let asked = $state('');
  let chosen = $state(0);
  let paletteField = $state<HTMLInputElement>();
  const found = $derived.by(() => {
    const key = titleKey(asked);
    return COMMANDS.filter(
      (command) =>
        titleKey(command.label()).includes(key) && !(shape && command.off?.(shape)),
    );
  });

  async function openPalette() {
    palette = true;
    asked = '';
    chosen = 0;
    menu = null;
    await tick();
    paletteField?.focus();
  }

  function runFound(command: Cmd | undefined) {
    palette = false;
    view?.focus();
    if (command) act(command.id);
  }

  function paletteKeys(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const step = e.key === 'ArrowDown' ? 1 : -1;
      chosen = (chosen + step + found.length) % Math.max(1, found.length);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      runFound(found[chosen]);
    }
  }

  function windowKeys(e: KeyboardEvent) {
    if (e.key !== 'Escape' || counting) return;
    // Cada pulsación cierra lo último que se abrió.
    if (menu) menu = null;
    else if (palette) runFound(undefined);
    else if (pop) closePop();
    else if (finding) closeFind();
    else if (painter) painter = null;
    else if (focus) focus = false;
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  // ── Cuentas para la barra de estado ───────────────────────────────────
  const count = $derived(shape ? words(shape.text) : 0);
  const picked = $derived(shape?.hasSelection ? words(shape.selected) : 0);
  const number = (n: number) => n.toLocaleString(i18n.locale);
  const reading = $derived(Math.max(1, Math.round(count / 200)));
</script>

<svelte:window
  onpointerdowncapture={pointerDown}
  onpointerup={pointerUp}
  onkeydowncapture={windowKeys}
  onresize={() => ((menu = null), (bubble = null))}
/>

{#snippet tool(id: string)}
  {@const command = BY_ID.get(id)!}
  <button
    type="button"
    class="tool"
    title={tip(command)}
    aria-label={command.label()}
    aria-pressed={command.on ? command.on(shape!, screen) : undefined}
    disabled={command.off?.(shape!)}
    onmousedown={hold}
    onclick={() => act(id)}
  >
    <Icon name={command.icon} size={16} />
  </button>
{/snippet}

{#snippet named(id: string, big = false)}
  {@const command = BY_ID.get(id)!}
  <button
    type="button"
    class={big ? 'big' : 'named'}
    title={tip(command)}
    aria-pressed={command.on ? command.on(shape!, screen) : undefined}
    disabled={command.off?.(shape!)}
    onmousedown={hold}
    onclick={() => act(id)}
  >
    <Icon name={command.icon} size={big ? 20 : 16} />
    <span>{command.label()}</span>
  </button>
{/snippet}

{#snippet drop(id: string, icon: string, label: string, big = false, bar: string | null = null)}
  <button
    type="button"
    class={big ? 'big' : 'tool drop'}
    title={label}
    aria-label={big ? undefined : label}
    aria-haspopup="true"
    aria-expanded={menu?.id === id}
    data-menu={id}
    disabled={shape!.plain}
    onmousedown={hold}
    onclick={(e) => openMenu(id, e)}
  >
    <span class="glyph">
      <Icon name={icon} size={big ? 20 : 16} />
      {#if bar !== null}<i style:background={bar}></i>{/if}
    </span>
    {#if big}<span>{label}</span>{:else}<Icon name="chevronDown" size={10} />{/if}
  </button>
{/snippet}

{#snippet group(name: string, body: Snippet)}
  <div class="group" role="group" aria-label={name}>
    <div class="rows">{@render body()}</div>
    <span class="name">{name}</span>
  </div>
{/snippet}

{#snippet swatches(current: string | null, choose: (color: string) => void)}
  <div class="swatches">
    {#each COLORS as color (color.value)}
      <button
        type="button"
        class="swatch"
        style:--c={color.value}
        title={color.name()}
        aria-label={color.name()}
        aria-pressed={current === color.value}
        onmousedown={hold}
        onclick={() => choose(color.value)}
      ></button>
    {/each}
  </div>
{/snippet}

<div class="word" class:focus class:marks class:painting={painter !== null}>
  <div class="ribbon">
    <div class="tabs" use:fit={5}>
      {@render start()}
      {#if shape && !focus}
        <div role="tablist" aria-label={t('Cinta de herramientas')}>
          {#each TABS as item (item.id)}
            <button
              type="button"
              role="tab"
              class:context={item.id === 'table'}
              aria-selected={tab === item.id}
              onmousedown={hold}
              onclick={() => (tab = item.id)}
            >
              {item.label}
            </button>
          {/each}
        </div>
        <button
          type="button"
          class="ask"
          onmousedown={hold}
          onclick={openPalette}
          title="{t('Buscar órdenes')} (Ctrl+{shift}+P)"
          aria-label={t('Buscar órdenes')}
        >
          <Icon name="search" size={14} />
          <span>{t('Buscar órdenes')}</span>
          <kbd>Ctrl+{shift}+P</kbd>
        </button>
        <div class="quick">
          {@render tool('undo')}
          {@render tool('redo')}
        </div>
      {/if}
      <div class="end">{@render end()}</div>
    </div>

    {#if shape && !focus}
      <div class="groups" role="tabpanel">
        {#if tab === 'home'}
          {#snippet clipboard()}
            <div class="row">{@render tool('cut')}{@render tool('copy')}</div>
            <div class="row">{@render tool('painter')}</div>
          {/snippet}
          {@render group(t('Portapapeles'), clipboard)}

          {#snippet font()}
            <div class="row">
              <select
                class="input font"
                aria-label={t('Tipo de letra')}
                title={t('Tipo de letra')}
                value={shape!.font ?? ''}
                disabled={shape!.plain}
                onchange={(e) => run(commands.font(e.currentTarget.value || null))}
              >
                <option value="">{t('Predeterminada')}</option>
                {#each Object.keys(FONTS) as id (id)}
                  <option value={id}>{FONT_NAMES[id]()}</option>
                {/each}
              </select>
              <select
                class="input size"
                aria-label={t('Tamaño de letra')}
                title={t('Tamaño de letra')}
                value={shape!.size ?? ''}
                disabled={shape!.plain}
                onchange={(e) => run(commands.size(Number(e.currentTarget.value) || null))}
              >
                <option value="">{t('Auto')}</option>
                {#each SIZES as px (px)}<option value={px}>{px}</option>{/each}
              </select>
              {@render drop('case', 'case', t('Cambiar mayúsculas y minúsculas'))}
              {@render tool('clear')}
            </div>
            <div class="row">
              {@render tool('bold')}
              {@render tool('italic')}
              {@render tool('underline')}
              {@render tool('strike')}
              {@render tool('sub')}
              {@render tool('sup')}
              {@render tool('code')}
              <span class="sep"></span>
              {@render drop('bg', 'highlight', t('Color de resaltado'), false, shape!.highlight || 'var(--warning)')}
              {@render drop('color', 'baseline', t('Color del texto'), false, shape!.color ?? 'var(--n-8)')}
            </div>
          {/snippet}
          {@render group(t('Fuente'), font)}

          {#snippet paragraph()}
            <div class="row">
              {@render tool('bullet')}
              {@render tool('ordered')}
              {@render tool('task')}
              <span class="sep"></span>
              {@render tool('outdent')}
              {@render tool('indent')}
            </div>
            <div class="row">
              {@render tool('left')}
              {@render tool('center')}
              {@render tool('right')}
              {@render tool('justify')}
              <span class="sep"></span>
              {@render drop('lh', 'lineHeight', t('Interlineado'))}
            </div>
          {/snippet}
          {@render group(t('Párrafo'), paragraph)}

          {#snippet styles()}
            <div class="gallery">
              {#each STYLES as kind (kind)}
                {@const command = BY_ID.get(`style.${kind}`)!}
                <button
                  type="button"
                  class="tile"
                  title={tip(command)}
                  aria-pressed={shape!.style === kind}
                  onmousedown={hold}
                  onclick={() => act(command.id)}
                >
                  <span class="sample {kind}">AaBbCc</span>
                  <span class="label">{command.label()}</span>
                </button>
              {/each}
            </div>
          {/snippet}
          {@render group(t('Estilos'), styles)}

          {#snippet editing()}
            <div class="row">{@render named('find')}</div>
            <div class="row">{@render named('replace')}</div>
          {/snippet}
          {@render group(t('Edición'), editing)}
        {:else if tab === 'insert'}
          {#snippet tables()}
            <div class="row">
              <button
                type="button"
                class="big"
                aria-haspopup="true"
                aria-expanded={menu?.id === 'table'}
                data-menu="table"
                disabled={!shape!.canInsert}
                onmousedown={hold}
                onclick={(e) => openMenu('table', e)}
              >
                <Icon name="table" size={20} />
                <span>{t('Tabla')}</span>
              </button>
            </div>
          {/snippet}
          {@render group(t('Tablas'), tables)}

          {#snippet links()}
            <div class="row">{@render named('link', true)}{@render named('wikilink', true)}</div>
          {/snippet}
          {@render group(t('Enlaces'), links)}

          {#snippet references()}
            <div class="row">{@render named('note', true)}{@render named('toc', true)}</div>
          {/snippet}
          {@render group(t('Referencias'), references)}

          {#snippet texts()}
            <div class="row">
              {@render named('rule', true)}
              {@render drop('symbol', 'omega', t('Símbolo'), true)}
              {@render named('date', true)}
            </div>
          {/snippet}
          {@render group(t('Texto'), texts)}
        {:else if tab === 'table'}
          {#snippet adding()}
            <div class="row">{@render named('rowAbove')}{@render named('colLeft')}</div>
            <div class="row">{@render named('rowBelow')}{@render named('colRight')}</div>
          {/snippet}
          {@render group(t('Añadir'), adding)}

          {#snippet removing()}
            <div class="row">{@render named('deleteRow')}{@render named('deleteCol')}</div>
            <div class="row">{@render named('deleteTable')}</div>
          {/snippet}
          {@render group(t('Quitar'), removing)}

          {#snippet merging()}
            <div class="row">{@render named('merge')}</div>
            <div class="row">{@render named('split')}</div>
          {/snippet}
          {@render group(t('Celdas'), merging)}

          {#snippet aligning()}
            <div class="row">
              {@render tool('left')}{@render tool('center')}{@render tool('right')}
            </div>
          {/snippet}
          {@render group(t('Alineación'), aligning)}
        {:else if tab === 'review'}
          {#snippet proofing()}
            <div class="row">{@render named('spell', true)}{@render named('count', true)}</div>
          {/snippet}
          {@render group(t('Revisión'), proofing)}
        {:else}
          {#snippet showing()}
            <div class="row">
              {@render named('nav', true)}
              {@render named('focus', true)}
              {@render named('marks', true)}
            </div>
          {/snippet}
          {@render group(t('Mostrar'), showing)}

          {#snippet zooming()}
            <div class="row">
              {@render named('zoomOut', true)}
              {@render named('zoomReset', true)}
              {@render named('zoomIn', true)}
            </div>
          {/snippet}
          {@render group(t('Zoom'), zooming)}
        {/if}
      </div>
    {/if}
  </div>
  {@render notice?.()}

  <div class="body">
    {#if shape && nav && !focus}
      <nav class="nav" aria-label={t('Títulos del artículo')}>
        <header>
          <h3>{t('Navegación')}</h3>
          <button
            type="button"
            class="icon-btn"
            onclick={() => (nav = false)}
            aria-label={t('Cerrar')}
            title={t('Cerrar')}
          >
            <Icon name="x" size={14} />
          </button>
        </header>
        {#if shape.outline.length === 0}
          <p class="hint">{t('Pon títulos en el artículo y saldrán aquí para saltar de uno a otro.')}</p>
        {:else}
          <ul>
            {#each shape.outline as heading, i (heading.pos)}
              <li>
                <button
                  type="button"
                  class="lvl{heading.level}"
                  aria-current={shape.section === i ? 'true' : undefined}
                  onclick={() => view && goToHeading(view, heading)}
                >
                  {heading.text}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </nav>
    {/if}

    <div class="canvas" bind:this={canvas} onscroll={() => void placeBubble()}>
      {#if finding && shape}
        <div class="find" role="search">
          <div class="line">
            <input
              class="input"
              bind:this={findField}
              bind:value={query}
              oninput={search}
              onkeydown={findKeys}
              aria-label={t('Buscar')}
              placeholder={t('Buscar')}
              spellcheck="false"
              autocomplete="off"
            />
            <span class="tally" aria-live="polite">
              {#if query === ''}
                &nbsp;
              {:else if shape.find.hits.length === 0}
                {t('Sin resultados')}
              {:else}
                {t('{n} de {total}', { n: shape.find.at + 1, total: shape.find.hits.length })}
              {/if}
            </span>
            <button
              type="button"
              class="tool"
              aria-pressed={exact}
              title={t('Distinguir mayúsculas')}
              aria-label={t('Distinguir mayúsculas')}
              onclick={() => ((exact = !exact), search())}
            >
              <Icon name="case" size={16} />
            </button>
            <button
              type="button"
              class="tool"
              title={t('Anterior')}
              aria-label={t('Anterior')}
              disabled={shape.find.hits.length === 0}
              onclick={() => view && finder.step(-1)(view.state, view.dispatch)}
            >
              <Icon name="chevronUp" size={16} />
            </button>
            <button
              type="button"
              class="tool"
              title={t('Siguiente')}
              aria-label={t('Siguiente')}
              disabled={shape.find.hits.length === 0}
              onclick={() => view && finder.step(1)(view.state, view.dispatch)}
            >
              <Icon name="chevronDown" size={16} />
            </button>
            <button
              type="button"
              class="tool"
              title={t('Cerrar')}
              aria-label={t('Cerrar')}
              onclick={closeFind}
            >
              <Icon name="x" size={16} />
            </button>
          </div>
          {#if finding === 'replace'}
            <div class="line">
              <input
                class="input"
                bind:value={swap}
                aria-label={t('Reemplazar por')}
                placeholder={t('Reemplazar por')}
                spellcheck="false"
                autocomplete="off"
              />
              <button
                type="button"
                class="btn quiet"
                disabled={shape.find.hits.length === 0}
                onclick={() => view && finder.replace(swap)(view.state, view.dispatch)}
              >
                {t('Reemplazar')}
              </button>
              <button
                type="button"
                class="btn quiet"
                disabled={shape.find.hits.length === 0}
                onclick={() => view && finder.replaceAll(swap)(view.state, view.dispatch)}
              >
                {t('Todos')}
              </button>
            </div>
          {/if}
        </div>
      {/if}

      {#if focus}
        <button type="button" class="leave btn quiet" onclick={() => (focus = false)}>
          <Icon name="minimize" size={14} />
          {t('Salir del modo concentración')}
        </button>
      {/if}

      <div class="sheet" style:zoom>
        {@render heading()}
        <div class="area" bind:this={host}></div>
        {#if shape && shape.notes.length > 0}
          <ol class="notes" aria-label={t('Notas al pie')}>
            {#each shape.notes as note, i (i)}<li>{note}</li>{/each}
          </ol>
        {/if}
      </div>
    </div>
  </div>

  {#if shape && !focus}
    <div class="status">
      <button type="button" onclick={() => (counting = true)} title={t('Contar palabras')}>
        {#if picked > 0}
          {t('{n} de {total} palabras', { n: number(picked), total: number(count) })}
        {:else}
          {tn(count, '{n} palabra', '{n} palabras')}
        {/if}
      </button>
      <span class:warn={stored > limit * 0.9} class:over={stored > limit}>
        {t('{n} de {total} caracteres', { n: number(stored), total: number(limit) })}
      </span>
      <span class="grow"></span>
      <button
        type="button"
        class="tool"
        aria-label={t('Alejar')}
        title={t('Alejar')}
        disabled={zoom === ZOOMS[0]}
        onclick={() => ui.zoom(-1)}
      >
        <Icon name="minus" size={14} />
      </button>
      <button type="button" class="zoom" title={t('Tamaño real')} onclick={() => ui.zoom(0)}>
        {Math.round(zoom * 100)} %
      </button>
      <button
        type="button"
        class="tool"
        aria-label={t('Acercar')}
        title={t('Acercar')}
        disabled={zoom === ZOOMS.at(-1)}
        onclick={() => ui.zoom(1)}
      >
        <Icon name="plus" size={14} />
      </button>
    </div>
  {/if}
</div>

<!-- Menús de la cinta -->
{#if menu && shape}
  <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px" role="menu">
    {#if menu.id === 'color'}
      {@render swatches(shape.color, (color) => pick(commands.color(color)))}
      <button type="button" class="entry" onmousedown={hold} onclick={() => pick(commands.color(null))}>
        {t('Automático')}
      </button>
    {:else if menu.id === 'bg'}
      {@render swatches(shape.highlight || null, (color) => pick(commands.highlight(color)))}
      <button type="button" class="entry" onmousedown={hold} onclick={() => pick(commands.highlight(null))}>
        {t('Sin resaltar')}
      </button>
    {:else if menu.id === 'case'}
      {#each ['sentence', 'lower', 'upper', 'title'] as id (id)}
        {@const command = BY_ID.get(id)!}
        <button
          type="button"
          class="entry"
          disabled={command.off?.(shape)}
          onmousedown={hold}
          onclick={() => ((menu = null), act(id))}
        >
          {command.label()}
        </button>
      {/each}
      {#if !shape.hasSelection}
        <p class="hint">{t('Selecciona antes el texto que quieres cambiar.')}</p>
      {/if}
    {:else if menu.id === 'lh'}
      {#each LINE_HEIGHTS as lh (lh)}
        <button
          type="button"
          class="entry"
          aria-pressed={shape.lh === lh}
          onmousedown={hold}
          onclick={() => pick(commands.lineHeight(lh))}
        >
          {lh.toLocaleString(i18n.locale, { minimumFractionDigits: 1 })}
        </button>
      {/each}
      <button type="button" class="entry" onmousedown={hold} onclick={() => pick(commands.lineHeight(null))}>
        {t('Predeterminado')}
      </button>
    {:else if menu.id === 'table'}
      <div class="grid" role="group" aria-label={t('Tamaño de la tabla')}>
        {#each { length: 6 } as _, r (r)}
          {#each { length: 8 } as __, c (c)}
            <button
              type="button"
              class:lit={r < gridAt.rows && c < gridAt.columns}
              aria-label={t('{columns} × {rows}', { columns: c + 1, rows: r + 1 })}
              onmousedown={hold}
              onpointerenter={() => (gridAt = { rows: r + 1, columns: c + 1 })}
              onfocus={() => (gridAt = { rows: r + 1, columns: c + 1 })}
              onclick={() => pick(commands.table(r + 1, c + 1))}
            ></button>
          {/each}
        {/each}
      </div>
      <p class="hint">
        {gridAt.rows > 0
          ? t('{columns} columnas × {rows} filas', { columns: gridAt.columns, rows: gridAt.rows })
          : t('Elige el tamaño de la tabla')}
      </p>
    {:else if menu.id === 'symbol'}
      <div class="symbols">
        {#each SYMBOLS as symbol (symbol)}
          <button type="button" onmousedown={hold} onclick={() => pick(commands.insertText(symbol))}>
            {symbol}
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<!-- La mini barra de la selección -->
{#if bubble && shape && !menu}
  <div
    class="bubble"
    style:left="{bubble.x}px"
    style:top="{bubble.y}px"
    role="toolbar"
    aria-label={t('Formato de la selección')}
  >
    {@render tool('bold')}
    {@render tool('italic')}
    {@render tool('underline')}
    {@render tool('strike')}
    {@render tool('highlight')}
    <span class="sep"></span>
    {@render tool('link')}
    {@render tool('wikilink')}
    {@render tool('clear')}
  </div>
{/if}

<!-- Recuadros junto al cursor -->
{#if pop && shape}
  <form
    class="pop"
    class:above={pop.above}
    style:left="{pop.x}px"
    style:top="{pop.y}px"
    onsubmit={submitPop}
  >
    {#if pop.kind === 'link'}
      <input
        class="input"
        bind:this={field}
        bind:value={href}
        aria-label={t('Dirección del enlace')}
        placeholder="https://ejemplo.org"
        spellcheck="false"
        autocomplete="off"
      />
    {:else if pop.kind === 'wiki'}
      <input
        class="input"
        bind:this={field}
        bind:value={wikiTitle}
        aria-label={t('Título del artículo al que enlaza')}
        placeholder={t('Título del artículo al que enlaza')}
        maxlength="120"
        autocomplete="off"
      />
      {#if matches.length > 0}
        <ul class="matches" aria-label={t('Artículos que coinciden')}>
          {#each matches as other (other)}
            <li>
              <button type="button" onclick={() => apply(commands.wikilink(other))}>{other}</button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if wanted !== '' && !exists}
        <p class="hint">{t('Ese artículo aún no existe: quien pulse el enlace podrá escribirlo.')}</p>
      {/if}
    {:else}
      <textarea
        class="input"
        bind:this={field}
        bind:value={noteText}
        aria-label={t('Texto de la nota al pie')}
        placeholder={t('Texto de la nota al pie')}
        rows="3"
        maxlength="500"
        spellcheck={spell.on}
      ></textarea>
    {/if}
    <div class="buttons">
      {#if pop.kind !== 'note' && (shape.link !== null || shape.wikilink !== null)}
        <button class="btn quiet" type="button" onclick={() => apply(commands.unlink)}>
          {t('Quitar enlace')}
        </button>
      {/if}
      <span class="grow"></span>
      <button class="btn quiet" type="button" onclick={closePop}>{t('Cancelar')}</button>
      <button
        class="btn primary"
        type="submit"
        disabled={pop.kind === 'link' ? !address : pop.kind === 'wiki' ? wanted === '' : noteText.trim() === ''}
      >
        {t('Aplicar')}
      </button>
    </div>
  </form>
{/if}

<!-- El buscador de órdenes -->
{#if palette && shape}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="veil" onclick={(e) => e.target === e.currentTarget && runFound(undefined)}>
    <div class="palette" role="dialog" aria-label={t('Buscar órdenes')}>
      <label>
        <Icon name="search" size={16} />
        <input
          bind:this={paletteField}
          bind:value={asked}
          oninput={() => (chosen = 0)}
          onkeydown={paletteKeys}
          placeholder={t('¿Qué quieres hacer?')}
          aria-label={t('Buscar órdenes')}
          spellcheck="false"
          autocomplete="off"
        />
      </label>
      {#if found.length === 0}
        <p class="hint">{t('Ninguna orden se llama así.')}</p>
      {:else}
        <ul>
          {#each found as command, i (command.id)}
            <li>
              <button
                type="button"
                class:chosen={i === chosen}
                onpointerenter={() => (chosen = i)}
                onclick={() => runFound(command)}
              >
                <Icon name={command.icon} size={16} />
                <span>{command.label()}</span>
                {#if command.keys}<kbd>{keysOf(command)}</kbd>{/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </div>
{/if}

{#if counting && shape}
  <Modal title={t('Contar palabras')} onclose={() => (counting = false)}>
    <dl class="counts">
      <dt>{t('Palabras')}</dt>
      <dd>{number(count)}</dd>
      <dt>{t('Caracteres (sin espacios)')}</dt>
      <dd>{number(shape.text.replace(/\s/g, '').length)}</dd>
      <dt>{t('Caracteres (con espacios)')}</dt>
      <dd>{number(shape.text.replace(/\n/g, '').length)}</dd>
      <dt>{t('Párrafos')}</dt>
      <dd>{number(shape.paragraphs)}</dd>
      <dt>{t('Tiempo de lectura')}</dt>
      <dd>{tn(reading, '{n} minuto', '{n} minutos')}</dd>
    </dl>
    <p class="hint">
      {t('Guardado, con sus marcas de formato, ocupa {n} de los {total} caracteres que caben.', {
        n: number(stored),
        total: number(limit),
      })}
    </p>
  </Modal>
{/if}

<style>
  .word {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--canvas);
  }

  /* ── Cinta ── */
  .ribbon {
    flex: none;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }
  .focus .ribbon {
    border-bottom: 0;
  }
  .tabs {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 36px;
    padding: 0 var(--s-1) 0 var(--s-3);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }
  /* Nada se encoge por su cuenta: lo decide `fit`, por este orden. */
  .tabs > :global(*) {
    flex: none;
  }
  .tabs:global(:not([data-tight='0'])) kbd,
  .tabs:global(:not([data-tight='0'], [data-tight='1'])) .ask span,
  .tabs:global(:is([data-tight='3'], [data-tight='4'], [data-tight='5']) .back-text) {
    display: none;
  }
  .tabs:global([data-tight='5']) [role='tab'] {
    padding: 0 6px;
  }
  .tabs:global([data-tight='5']) [role='tab'][aria-selected='true']::after {
    left: 6px;
    right: 6px;
  }
  .tabs [role='tablist'] {
    display: flex;
  }
  .end {
    display: flex;
    margin-left: auto;
  }
  .ask ~ .end {
    margin-left: 0;
  }
  .tabs [role='tab'] {
    position: relative;
    height: 36px;
    padding: 0 var(--s-3);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    white-space: nowrap;
    transition: color var(--fast);
  }
  .tabs [role='tab']:hover {
    color: var(--n-8);
  }
  .tabs [role='tab'][aria-selected='true'] {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .tabs [role='tab'][aria-selected='true']::after {
    content: '';
    position: absolute;
    left: var(--s-3);
    right: var(--s-3);
    bottom: -1px;
    height: 2px;
    border-radius: var(--r-full) var(--r-full) 0 0;
    background: var(--n-8);
  }
  .tabs [role='tab'].context {
    color: var(--n-7);
  }
  .ask {
    margin-left: auto;
    min-width: 28px;
    height: 28px;
    justify-content: center;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: 0 var(--s-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--n-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    transition:
      border-color var(--fast),
      color var(--fast);
  }
  .ask span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ask:hover {
    border-color: var(--n-5);
    color: var(--n-8);
  }
  kbd {
    flex: none;
    font-family: inherit;
    font-size: var(--t-2xs);
    color: var(--n-6);
  }
  .quick {
    display: flex;
    flex: none;
  }
  .groups {
    display: flex;
    align-items: stretch;
    min-height: 88px;
    padding: var(--s-1) var(--s-1) 0;
    overflow: auto hidden;
    scrollbar-width: thin;
  }
  .group {
    flex: none;
    display: flex;
    flex-direction: column;
    padding: 0 var(--s-2);
    border-right: 1px solid var(--line);
  }
  .group:last-child {
    border-right: none;
  }
  .rows {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 1px;
  }
  .name {
    padding: 1px 0 3px;
    text-align: center;
    color: var(--n-6);
    font-size: var(--t-2xs);
    line-height: 1.2;
  }
  .sep {
    flex: none;
    width: 1px;
    height: 18px;
    margin: 0 3px;
    background: var(--n-4);
  }

  /* Botones de la cinta */
  .tool,
  .named,
  .big {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--r-sm);
    color: var(--n-7);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tool {
    width: 28px;
    height: 28px;
  }
  .tool.drop {
    width: 36px;
    gap: 1px;
  }
  .named {
    height: 28px;
    gap: var(--s-2);
    padding: 0 var(--s-2);
    font-size: var(--t-sm);
    white-space: nowrap;
  }
  .big {
    min-width: 56px;
    height: 60px;
    flex-direction: column;
    gap: var(--s-1);
    padding: 0 var(--s-2);
    font-size: var(--t-xs);
    white-space: nowrap;
  }
  :is(.tool, .named, .big):hover:not(:disabled) {
    background: var(--n-3);
    color: var(--n-8);
  }
  :is(.tool, .named, .big)[aria-pressed='true'],
  :is(.tool, .big)[aria-expanded='true'] {
    background: var(--n-4);
    color: var(--n-8);
  }
  :is(.tool, .named, .big):disabled {
    opacity: 0.35;
  }
  .glyph {
    position: relative;
    display: grid;
    place-items: center;
  }
  .glyph i {
    position: absolute;
    left: 1px;
    right: 1px;
    bottom: -4px;
    height: 3px;
    border-radius: 1px;
  }
  select.input {
    height: 28px;
    padding: 0 var(--s-1);
    font-size: var(--t-sm);
  }
  select.font {
    width: 136px;
  }
  select.size {
    width: 64px;
    margin-left: 2px;
  }

  /* Galería de estilos: cada uno se ve como quedará */
  .gallery {
    display: flex;
    gap: var(--s-1);
  }
  .tile {
    width: 84px;
    height: 60px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: var(--s-1) var(--s-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--n-2);
    text-align: left;
    overflow: hidden;
    transition: border-color var(--fast);
  }
  .tile:hover {
    border-color: var(--n-5);
  }
  .tile[aria-pressed='true'] {
    border-color: var(--line-focus);
    background: var(--n-3);
  }
  .sample {
    color: var(--n-7);
    font-size: var(--t-sm);
    line-height: 1.5;
    white-space: nowrap;
  }
  .sample.h1 {
    color: var(--n-8);
    font-size: 17px;
    font-weight: var(--w-strong);
  }
  .sample.h2 {
    color: var(--n-8);
    font-size: 15px;
    font-weight: var(--w-strong);
  }
  .sample.h3 {
    color: var(--n-6);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.04em;
    text-transform: uppercase;
    line-height: 2;
  }
  .sample.quote {
    padding-left: var(--s-2);
    border-left: 2px solid var(--n-5);
    color: var(--n-6);
  }
  .sample.code {
    font-family: var(--mono);
    font-size: var(--t-xs);
    line-height: 1.8;
  }
  .label {
    color: var(--n-6);
    font-size: var(--t-2xs);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* ── Cuerpo: navegación y hoja ── */
  .body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .nav {
    flex: none;
    width: clamp(150px, 26%, 220px);
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--line);
    background: var(--n-1);
    overflow-y: auto;
  }
  .nav header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--s-2) var(--s-2) var(--s-2) var(--s-3);
  }
  .nav h3 {
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }
  .nav .icon-btn {
    width: 24px;
    height: 24px;
  }
  .nav .hint {
    margin: 0;
    padding: 0 var(--s-3);
    line-height: 1.5;
  }
  .nav ul {
    margin: 0;
    padding: 0 var(--s-1) var(--s-3);
    list-style: none;
  }
  .nav li button {
    width: 100%;
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-sm);
    line-height: 1.4;
    text-align: left;
    overflow-wrap: anywhere;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .nav li button.lvl2 {
    padding-left: var(--s-4);
  }
  .nav li button.lvl3 {
    padding-left: var(--s-5);
    color: var(--n-6);
  }
  .nav li button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .nav li button[aria-current='true'] {
    background: var(--n-3);
    color: var(--n-8);
  }
  .canvas {
    flex: 1;
    min-width: 0;
    overflow: auto;
    padding: var(--s-5) var(--s-4) var(--s-7);
    container-type: inline-size;
  }
  .sheet {
    width: min(100%, 816px);
    min-height: 100%;
    margin: 0 auto;
    padding: 56px 72px 72px;
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    border: 1px solid var(--line);
    border-radius: var(--r-xs);
    background: var(--panel);
  }
  @container (max-width: 640px) {
    .sheet {
      padding: var(--s-5) var(--s-4) var(--s-6);
    }
  }
  .area {
    flex: 1;
    display: flex;
    flex-direction: column;
  }
  .area :global(.ProseMirror) {
    flex: 1;
    min-height: 420px;
    max-width: none;
  }
  .painting .area {
    cursor: copy;
  }
  .marks .area :global(.ProseMirror :is(p, h2, h3, h4)::after) {
    content: '¶';
    margin-left: 2px;
    color: var(--n-6);
    font-weight: 400;
  }
  .notes {
    margin: 0;
    padding: var(--s-3) 0 0 var(--s-5);
    border-top: 1px solid var(--line);
    color: var(--n-6);
    font-size: var(--t-sm);
    line-height: 1.5;
  }
  .leave {
    position: absolute;
    top: var(--s-2);
    right: var(--s-5);
    z-index: 2;
    height: 28px;
    gap: var(--s-2);
    padding: 0 var(--s-3);
    font-size: var(--t-xs);
    opacity: 0.6;
  }
  .leave:hover,
  .leave:focus-visible {
    opacity: 1;
  }

  /* Buscar y reemplazar */
  .find {
    position: absolute;
    top: var(--s-2);
    right: var(--s-5);
    z-index: 3;
    width: min(calc(100% - var(--s-6)), 400px);
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--raised);
    box-shadow: var(--shadow-pop);
    animation: pop-in var(--enter);
  }
  .line {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .line .input {
    flex: 1;
    min-width: 0;
    height: 32px;
    margin-right: var(--s-1);
  }
  .line .btn {
    height: 32px;
    padding: 0 var(--s-3);
    font-size: var(--t-sm);
  }
  .tally {
    flex: none;
    min-width: 76px;
    padding: 0 var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    text-align: right;
    white-space: nowrap;
  }

  /* ── Barra de estado ── */
  .status {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: 28px;
    padding: 0 var(--s-3);
    border-top: 1px solid var(--line);
    background: var(--panel);
    color: var(--n-6);
    font-size: var(--t-xs);
    white-space: nowrap;
  }
  .status > button:not(.tool) {
    padding: 2px var(--s-1);
    border-radius: var(--r-sm);
    color: inherit;
  }
  .status > button:not(.tool):hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .status .tool {
    width: 22px;
    height: 22px;
  }
  .status .zoom {
    min-width: 48px;
    text-align: center;
  }
  .status .warn {
    color: var(--warning);
  }
  .status .over {
    color: var(--danger);
    font-weight: var(--w-strong);
  }
  .grow {
    flex: 1;
  }

  /* ── Lo que flota: menús, mini barra y recuadros ── */
  .menu,
  .bubble,
  .pop {
    position: fixed;
    z-index: 40;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--raised);
    box-shadow: var(--shadow-pop);
    animation: fade-in var(--enter);
  }
  .menu {
    animation-name: pop-in;
    min-width: 168px;
    max-width: 260px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: var(--s-2);
  }
  .menu .hint {
    margin: var(--s-1) 0 0;
    padding: 0 var(--s-1);
    line-height: 1.4;
  }
  .entry {
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-sm);
    text-align: left;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .entry:hover:not(:disabled) {
    background: var(--n-3);
    color: var(--n-8);
  }
  .entry[aria-pressed='true'] {
    background: var(--n-4);
    color: var(--n-8);
  }
  .entry:disabled {
    opacity: 0.4;
  }
  .swatches {
    display: grid;
    grid-template-columns: repeat(5, 28px);
    gap: var(--s-1);
    padding-bottom: var(--s-1);
  }
  .swatch {
    width: 28px;
    height: 28px;
    border-radius: var(--r-sm);
    background: var(--c);
    outline: 2px solid transparent;
    outline-offset: 1px;
    transition: outline-color var(--fast);
  }
  .swatch:hover,
  .swatch[aria-pressed='true'] {
    outline-color: var(--n-8);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(8, 20px);
    gap: 3px;
  }
  .grid button {
    width: 20px;
    height: 20px;
    border: 1px solid var(--n-5);
    border-radius: 2px;
    background: var(--n-1);
  }
  .grid button.lit {
    border-color: var(--n-7);
    background: var(--n-4);
  }
  .symbols {
    display: grid;
    grid-template-columns: repeat(8, 28px);
    gap: 2px;
  }
  .symbols button {
    height: 28px;
    border-radius: var(--r-sm);
    color: var(--n-8);
    font-size: var(--t-md);
  }
  .symbols button:hover {
    background: var(--n-3);
  }
  .bubble {
    display: flex;
    align-items: center;
    gap: 1px;
    padding: 3px;
    transform: translateX(-50%);
  }
  .pop {
    width: 360px;
    max-width: calc(100vw - 16px);
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-3);
  }
  .pop.above {
    transform: translateY(-100%);
  }
  .pop textarea.input {
    height: auto;
    padding: var(--s-2) var(--s-3);
    line-height: 1.5;
    resize: vertical;
  }
  .pop .hint {
    margin: 0;
    line-height: 1.4;
  }
  .buttons {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }
  .buttons .btn {
    height: 32px;
    padding: 0 var(--s-3);
    font-size: var(--t-sm);
  }
  .matches {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-1);
  }
  .matches button {
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-sm);
  }
  .matches button:hover {
    background: var(--n-4);
    color: var(--n-8);
  }

  /* Buscador de órdenes */
  .veil {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 12vh var(--s-4) 0;
    background: var(--scrim);
    animation: fade-in var(--enter);
  }
  .palette {
    width: min(100%, 480px);
    max-height: 60vh;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    background: var(--raised);
    box-shadow: var(--shadow-pop);
    animation: pop-in var(--enter);
    overflow: hidden;
  }
  .palette label {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: 0 var(--s-3);
    border-bottom: 1px solid var(--line);
    color: var(--n-6);
  }
  .palette input {
    flex: 1;
    min-width: 0;
    height: 44px;
    background: none;
    border: none;
    outline: none;
    color: var(--n-8);
    font: inherit;
  }
  .palette input::placeholder {
    color: var(--n-6);
  }
  .palette ul {
    margin: 0;
    padding: var(--s-1);
    list-style: none;
    overflow-y: auto;
  }
  .palette li button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-sm);
    text-align: left;
  }
  .palette li button span {
    flex: 1;
  }
  .palette li button.chosen {
    background: var(--n-3);
    color: var(--n-8);
  }
  .palette .hint {
    margin: 0;
    padding: var(--s-3);
  }
  .counts {
    margin: 0 0 var(--s-3);
    display: grid;
    grid-template-columns: 1fr auto;
    gap: var(--s-2) var(--s-4);
    color: var(--n-7);
  }
  .counts dd {
    margin: 0;
    color: var(--n-8);
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
</style>
