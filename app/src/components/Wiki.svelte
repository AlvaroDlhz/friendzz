<script lang="ts">
  // La wiki de un canal. Cualquier miembro escribe artículos; llegan «sin
  // validar» hasta que la mayoría los da por buenos, o los marca como
  // falsos. De cada artículo cuelga una conversación, y arriba hay un
  // buscador que mira títulos y textos.
  import { openLink, type WikiArticle } from '../lib/api';
  import { formatDay } from '../lib/format';
  import { t, tn } from '../lib/i18n.svelte';
  import { spell } from '../lib/spell.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import '../lib/wiki.css';
  import { blocks, FONTS, titleKey, type Block, type List, type Para, type Span } from '../lib/wiki';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import WikiEditor from './WikiEditor.svelte';

  type Status = WikiArticle['status'];
  const MAX_BODY = 20000;
  const STATUS: Record<Status, { label: () => string; icon: string }> = {
    validated: { label: () => t('Validado'), icon: 'verified' },
    unverified: { label: () => t('Sin validar'), icon: 'unknown' },
    false: { label: () => t('Marcado como falso'), icon: 'alert' },
  };

  const silenced = $derived(app.server?.silenced ?? false);
  const article = $derived(app.wikiOpen);

  // ── Lista y buscador ──────────────────────────────────────────────────
  let query = $state('');
  let filter = $state<Status | 'all'>('all');
  /** Lo que devolvió el buscador; `null` si no se está buscando. */
  let results = $state<WikiArticle[] | null>(null);
  const searching = $derived(query.trim() !== '');
  const base = $derived(searching ? (results ?? []) : app.wiki);
  const shown = $derived(filter === 'all' ? base : base.filter((w) => w.status === filter));
  const counts = $derived({
    validated: base.filter((w) => w.status === 'validated').length,
    unverified: base.filter((w) => w.status === 'unverified').length,
    false: base.filter((w) => w.status === 'false').length,
  });

  $effect(() => {
    const text = query.trim();
    // Si cambia la wiki mientras se busca, se vuelve a buscar.
    void app.wiki;
    if (text === '') {
      results = null;
      return;
    }
    const timer = setTimeout(() => {
      app
        .searchWiki(text)
        .then((found) => {
          if (query.trim() === text) results = found;
        })
        .catch((e) => app.notify(errorText(e), 'error'));
    }, 120);
    return () => clearTimeout(timer);
  });

  function open(id: string) {
    app.openWikiArticle(id).catch((e) => app.notify(errorText(e), 'error'));
  }

  // ── Leer ──────────────────────────────────────────────────────────────
  const content = $derived(article ? blocks(article.body) : []);
  /** Los artículos de esta wiki por título, para los enlaces entre ellos. */
  const byTitle = $derived(new Map(app.wiki.map((w) => [titleKey(w.title), w.id])));
  const lead = $derived(article ? article.up - article.down : 0);
  let voting = $state(false);

  async function vote(kind: 'up' | 'down') {
    if (!article || voting) return;
    const mine = article.myVote === 1 ? 'up' : article.myVote === -1 ? 'down' : 'none';
    voting = true;
    try {
      // Pulsar lo que ya dije lo retira.
      await app.voteWiki(article.id, mine === kind ? 'none' : kind);
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      voting = false;
    }
  }

  function follow(title: string) {
    const id = byTitle.get(titleKey(title));
    if (id) open(id);
    else if (!silenced) startNew(title);
  }

  function talk(target: WikiArticle) {
    app.openWikiThread(target).catch((e) => app.notify(errorText(e), 'error'));
  }

  // ── Escribir ──────────────────────────────────────────────────────────
  /** El artículo que se está escribiendo (`'new'`) o cambiando. */
  let editing = $state<WikiArticle | 'new' | null>(null);
  let title = $state('');
  let body = $state('');
  let busy = $state(false);
  let error = $state('');
  let deleting = $state<WikiArticle | null>(null);
  const ready = $derived(
    title.trim() !== '' && body.trim() !== '' && body.trim().length <= MAX_BODY,
  );

  function startNew(withTitle = '') {
    title = withTitle;
    body = '';
    error = '';
    editing = 'new';
  }

  function startEdit(target: WikiArticle) {
    title = target.title;
    body = target.body;
    error = '';
    editing = target;
  }

  async function save() {
    if (!ready || busy || !editing) return;
    busy = true;
    error = '';
    try {
      if (editing === 'new') await app.addWikiArticle(title.trim(), body.trim());
      else await app.editWikiArticle(editing.id, title.trim(), body.trim());
      editing = null;
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  /** Del título, Intro lleva al texto en vez de guardar. */
  function titleKeys(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    const sheet = (e.currentTarget as HTMLElement).closest('.editor');
    sheet?.querySelector<HTMLElement>('.ProseMirror')?.focus();
  }

  /** Las clases que pintan el formato de un trozo de texto. */
  function look(item: Span): string {
    return [
      item.strong && 'b',
      item.em && 'i',
      item.under && 'u',
      item.strike && 's',
      (item.mark || item.bg) && 'hl',
    ]
      .filter(Boolean)
      .join(' ');
  }

  /** Color, tamaño y tipo de letra de un trozo. El formato ya los validó. */
  function css(item: Span): string | undefined {
    const out: string[] = [];
    if (item.color) out.push(`color: ${item.color}`);
    if (item.bg) out.push(`--hl: ${item.bg}`);
    if (item.size) out.push(`font-size: ${item.size}px`);
    if (item.font && FONTS[item.font]) out.push(`font-family: ${FONTS[item.font]}`);
    return out.length > 0 ? out.join('; ') : undefined;
  }

  /** Cómo se coloca un párrafo: alineación e interlineado. */
  function place(para: Para): string | undefined {
    const out: string[] = [];
    if (para.align) out.push(`text-align: ${para.align}`);
    if (para.lh) out.push(`line-height: ${para.lh}`);
    return out.length > 0 ? out.join('; ') : undefined;
  }

  /** Todos los trozos de texto del artículo, en el orden en que se leen. */
  function* everySpan(all: Block[]): Generator<Span> {
    function* inList(list: List): Generator<Span> {
      for (const item of list.items) {
        yield* item.spans;
        for (const inner of item.lists) yield* inList(inner);
      }
    }
    for (const block of all) {
      if (block.kind === 'heading' || block.kind === 'para') yield* block.spans;
      else if (block.kind === 'list') yield* inList(block);
      else if (block.kind === 'quote') for (const para of block.paras) yield* para.spans;
      else if (block.kind === 'table') {
        for (const row of block.rows) for (const cell of row) yield* cell.spans;
      }
    }
  }
  const notes = $derived(
    [...everySpan(content)].flatMap((item) => (item.note !== undefined ? [item.note] : [])),
  );
  /** Los títulos de dentro del artículo, para el índice. */
  const outline = $derived(
    content.flatMap((block, at) =>
      block.kind === 'heading'
        ? [{ at, level: block.level, text: block.spans.map((s) => s.text).join('') }]
        : [],
    ),
  );
  let reader = $state<HTMLElement>();
  function jump(at: number) {
    reader?.querySelector(`[data-at="${at}"]`)?.scrollIntoView({ block: 'start' });
  }

  async function remove() {
    if (!deleting || busy) return;
    busy = true;
    try {
      await app.deleteWikiArticle(deleting.id);
      deleting = null;
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }
</script>

{#snippet badge(status: Status)}
  <span class="badge {status}">
    <Icon name={STATUS[status].icon} size={14} />
    {STATUS[status].label()}
  </span>
{/snippet}

<!-- El estado en una tarjeta: casi todas están sin validar, así que solo
     destaca lo que ya tiene veredicto. Si va camino de tenerlo, cuánto lleva. -->
{#snippet state(item: WikiArticle)}
  {@const ahead = item.up - item.down}
  <span class="row-state {item.status}">
    <Icon name={STATUS[item.status].icon} size={14} />
    {STATUS[item.status].label()}
    {#if item.status === 'unverified' && ahead > 0}
      <span>· {t('{n} de {total}', { n: ahead, total: item.need })}</span>
    {/if}
  </span>
{/snippet}

{#snippet piece(item: Span)}
  {#if item.code}<code style={css(item)}>{item.text}</code>{:else if item.url !== undefined}<a
      class={look(item)}
      style={css(item)}
      href={item.url}
      onclick={(e) => {
        e.preventDefault();
        openLink(item.url!);
      }}>{item.text}</a
    >{:else if item.wiki !== undefined}<button
      type="button"
      class="wikilink {look(item)}"
      class:missing={!byTitle.has(titleKey(item.wiki))}
      style={css(item)}
      title={byTitle.has(titleKey(item.wiki))
        ? t('Abrir «{title}»', { title: item.wiki })
        : t('Aún no existe. Pulsa para escribirlo.')}
      onclick={() => follow(item.wiki!)}>{item.text}</button
    >{:else if look(item) || css(item)}<span class={look(item)} style={css(item)}>{item.text}</span
    >{:else}{item.text}{/if}
{/snippet}

{#snippet spans(all: Span[])}
  {#each all as item, i (i)}{#if item.note !== undefined}<sup
        class="wiki-note"
        title={item.note}
        aria-label={t('Nota al pie: {text}', { text: item.note })}
      ></sup>{:else if item.pos === 'sub'}<sub>{@render piece(item)}</sub
      >{:else if item.pos === 'sup'}<sup>{@render piece(item)}</sup>{:else}{@render piece(
        item,
      )}{/if}{/each}
{/snippet}

{#snippet items(list: List)}
  {#each list.items as item, i (i)}
    <li data-checked={list.style === 'task' ? String(item.checked) : undefined}>
      {#if list.style === 'task'}<span class="state">{item.checked ? t('Hecho') : t('Por hacer')}:</span
        >{/if}{@render spans(item.spans)}{#each item.lists as inner, j (j)}{@render listing(inner)}{/each}
    </li>
  {/each}
{/snippet}

{#snippet listing(list: List)}
  {#if list.style === 'ordered'}
    <ol>{@render items(list)}</ol>
  {:else}
    <ul class:tasks={list.style === 'task'}>{@render items(list)}</ul>
  {/if}
{/snippet}

{#snippet rendered(all: Block[])}
  <div class="wiki-prose" bind:this={reader}>
    {#each all as block, i (i)}
      {#if block.kind === 'heading'}
        <svelte:element this={`h${block.level + 1}`} data-at={i} style={place(block)}>
          {@render spans(block.spans)}
        </svelte:element>
      {:else if block.kind === 'para'}
        <p style={place(block)}>{@render spans(block.spans)}</p>
      {:else if block.kind === 'list'}
        {@render listing(block)}
      {:else if block.kind === 'quote'}
        <blockquote>
          {#each block.paras as para, j (j)}<p style={place(para)}>{@render spans(para.spans)}</p>{/each}
        </blockquote>
      {:else if block.kind === 'code'}
        <pre>{block.text}</pre>
      {:else if block.kind === 'toc'}
        <nav class="wiki-toc" aria-label={t('Índice')}>
          <p class="toc-title">{t('Índice')}</p>
          {#if outline.length === 0}
            <p class="toc-empty">{t('Este artículo no tiene títulos.')}</p>
          {:else}
            <ol>
              {#each outline as heading (heading.at)}
                <li class="lvl{heading.level}">
                  <button type="button" onclick={() => jump(heading.at)}>{heading.text}</button>
                </li>
              {/each}
            </ol>
          {/if}
        </nav>
      {:else if block.kind === 'table'}
        <table>
          <tbody>
            {#each block.rows as row, j (j)}
              <tr>
                {#each row as cell, k (k)}
                  <td colspan={cell.colspan} rowspan={cell.rowspan}>
                    <p style={place(cell)}>{@render spans(cell.spans)}</p>
                  </td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <hr />
      {/if}
    {/each}
  </div>
  {#if notes.length > 0}
    <ol class="notes" aria-label={t('Notas al pie')}>
      {#each notes as note, i (i)}<li>{note}</li>{/each}
    </ol>
  {/if}
{/snippet}

<section class="wiki" class:writing={editing !== null}>
  {#if editing}
    <!-- Escribir o cambiar un artículo -->
    <div class="editor">
      <div class="bar top">
        <button type="button" class="back" onclick={() => (editing = null)}>
          <Icon name="chevronLeft" size={16} />
          {t('Cancelar')}
        </button>
        <span class="grow"></span>
        <button class="btn primary" type="button" disabled={!ready || busy} onclick={save}>
          {editing === 'new' ? t('Publicar artículo') : t('Guardar cambios')}
        </button>
      </div>
      {#if error || body.trim().length > MAX_BODY}
        <p class="strip error" role="alert">
          {error ||
            t('El artículo es demasiado largo: sobran {n} caracteres.', {
              n: body.trim().length - MAX_BODY,
            })}
        </p>
      {:else if editing !== 'new' && (editing.up > 0 || editing.down > 0)}
        <p class="strip notice">
          <Icon name="alert" size={16} />
          {t('Al guardar, el artículo vuelve a estar sin validar: los votos eran para el texto anterior.')}
        </p>
      {/if}
      <WikiEditor
        value={body}
        onchange={(text) => (body = text)}
        titles={app.wiki.filter((w) => w !== editing).map((w) => w.title)}
        limit={MAX_BODY}
      >
        {#snippet heading()}
          <!-- svelte-ignore a11y_autofocus -->
          <input
            class="title-input"
            aria-label={t('Título del artículo')}
            placeholder={t('Título del artículo')}
            spellcheck={spell.on}
            bind:value={title}
            onkeydown={titleKeys}
            maxlength="120"
            autocomplete="off"
            autofocus={editing === 'new'}
          />
        {/snippet}
      </WikiEditor>
    </div>
  {:else}
  <div class="inner" class:wide={!article}>
    {#if article}
      <!-- Leer un artículo -->
      <div class="bar">
        <button class="back" onclick={() => app.closeWikiArticle()}>
          <Icon name="chevronLeft" size={16} />
          {t('Todos los artículos')}
        </button>
        <span class="grow"></span>
        <button
          class="talk"
          class:unread={(article.thread?.unread ?? 0) > 0}
          class:on={app.thread?.article?.id === article.id}
          onclick={() => talk(article)}
        >
          <Icon name="thread" size={16} />
          {article.thread
            ? tn(article.thread.count, '{n} mensaje', '{n} mensajes')
            : t('Conversación')}
        </button>
        {#if article.mine}
          <button
            class="icon-btn"
            onclick={() => startEdit(article)}
            title={t('Cambiar')}
            aria-label={t('Cambiar «{title}»', { title: article.title })}
          >
            <Icon name="pencil" size={16} />
          </button>
        {/if}
        {#if article.canDelete}
          <button
            class="icon-btn"
            onclick={() => (deleting = article)}
            title={t('Quitar')}
            aria-label={t('Quitar «{title}»', { title: article.title })}
          >
            <Icon name="trash" size={16} />
          </button>
        {/if}
      </div>

      <article>
        <h1>{article.title}</h1>
        <p class="meta">
          <span>
            {article.mine ? t('Escrito por ti') : t('De {name}', { name: article.authorName })}
          </span>
          <span>
            {article.edited > article.created
              ? t('Cambiado el {date}', { date: formatDay(article.edited) })
              : formatDay(article.created)}
          </span>
        </p>

        <div class="verdict {article.status}">
          <div class="verdict-text">
            {@render badge(article.status)}
            <p>
              {#if article.status === 'validated'}
                {t('La mayoría lo da por bueno.')}
              {:else if article.status === 'false'}
                {t('La mayoría cree que no es correcto. Léelo con cuidado.')}
              {:else}
                {tn(
                  article.need - lead,
                  'Todavía no lo ha revisado suficiente gente. Falta {n} validación más.',
                  'Todavía no lo ha revisado suficiente gente. Faltan {n} validaciones más.',
                )}
              {/if}
            </p>
            <p class="tally">
              <span>{tn(article.up, '{n} persona lo valida', '{n} personas lo validan')}</span>
              <span>
                {tn(article.down, '{n} lo marca como falso', '{n} lo marcan como falso')}
              </span>
            </p>
          </div>
          {#if article.mine}
            <p class="hint own">{t('Es tuyo: lo validan los demás.')}</p>
          {:else}
            <div class="votes">
              <button
                class="vote up"
                aria-pressed={article.myVote === 1}
                disabled={voting || silenced}
                onclick={() => vote('up')}
              >
                <Icon name="check" size={16} />
                {article.myVote === 1 ? t('Lo validas') : t('Validar')}
              </button>
              <button
                class="vote down"
                aria-pressed={article.myVote === -1}
                disabled={voting || silenced}
                onclick={() => vote('down')}
              >
                <Icon name="alert" size={16} />
                {article.myVote === -1 ? t('Lo marcas como falso') : t('Marcar como falso')}
              </button>
            </div>
          {/if}
        </div>

        {@render rendered(content)}
      </article>
    {:else}
      <!-- Todos los artículos -->
      <div class="bar">
        <label class="search">
          <Icon name="search" size={16} />
          <input
            type="search"
            placeholder={t('Buscar en la wiki')}
            aria-label={t('Buscar en la wiki')}
            bind:value={query}
            autocomplete="off"
          />
        </label>
        {#if !silenced}
          <button class="btn primary" onclick={() => startNew()}>
            <Icon name="plus" size={16} />
            {t('Nuevo artículo')}
          </button>
        {/if}
      </div>

      {#if base.length > 0}
        <div class="filter wrap" role="group" aria-label={t('Qué artículos ver')}>
          <button aria-pressed={filter === 'all'} onclick={() => (filter = 'all')}>
            {t('Todos')} <span>{base.length}</span>
          </button>
          <button aria-pressed={filter === 'validated'} onclick={() => (filter = 'validated')}>
            {t('Validados')} <span>{counts.validated}</span>
          </button>
          <button aria-pressed={filter === 'unverified'} onclick={() => (filter = 'unverified')}>
            {t('Sin validar')} <span>{counts.unverified}</span>
          </button>
          {#if counts.false > 0 || filter === 'false'}
            <button aria-pressed={filter === 'false'} onclick={() => (filter = 'false')}>
              {t('Falsos')} <span>{counts.false}</span>
            </button>
          {/if}
        </div>
      {/if}

      {#if shown.length === 0}
        <div class="empty">
          <Icon name={searching ? 'search' : 'wiki'} size={28} />
          {#if searching && results === null}
            <p class="hint">{t('Buscando…')}</p>
          {:else if searching}
            <strong>{t('Nada coincide con «{query}»', { query: query.trim() })}</strong>
            <p class="hint">{t('Prueba con otras palabras, o escribe tú ese artículo.')}</p>
          {:else if app.wiki.length > 0}
            <strong>{t('No hay artículos así')}</strong>
            <p class="hint">{t('Elige otro filtro para ver los demás.')}</p>
          {:else}
            <strong>{t('Aún no hay artículos')}</strong>
            <p class="hint">
              {t('Escribe el primero. Aparecerá sin validar hasta que la mayoría lo dé por bueno.')}
            </p>
          {/if}
        </div>
      {:else}
        <ul class="list">
          {#each shown as item (item.id)}
            <li>
              <button class="row" onclick={() => open(item.id)}>
                {@render state(item)}
                <span class="row-title">{item.title}</span>
                {#if item.excerpt.trim()}<span class="excerpt">{item.excerpt}</span>{/if}
                <span class="row-foot">
                  <Avatar id={item.author} name={item.authorName} size={20} />
                  <span class="row-author">{item.mine ? t('Tú') : item.authorName}</span>
                  <span class="row-day">{formatDay(item.edited)}</span>
                  {#if item.thread}
                    <span
                      class="row-talk"
                      class:unread={item.thread.unread > 0}
                      title={t('Conversación')}
                    >
                      <Icon name="thread" size={14} />
                      {item.thread.count}
                    </span>
                  {/if}
                </span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}
  </div>
  {/if}
</section>

{#if deleting}
  <Modal title={t('¿Quitar este artículo?')} onclose={() => (deleting = null)}>
    <div class="confirm">
      <p>
        {t('Se quitará «{title}» para todos, con su conversación. No se puede deshacer.', {
          title: deleting.title,
        })}
      </p>
      <div class="actions">
        <button class="btn quiet" onclick={() => (deleting = null)}>{t('Cancelar')}</button>
        <button class="btn danger" onclick={remove} disabled={busy}>{t('Quitar artículo')}</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .wiki {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow-y: auto;
    animation: fade-in var(--enter);
  }
  .wiki.writing {
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .inner {
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
    padding: var(--s-4);
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  /* La lista aprovecha más ancho que la lectura. */
  .inner.wide {
    max-width: 1080px;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2) var(--s-3);
  }
  .grow {
    flex: 1;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }

  /* Buscador */
  .search {
    flex: 1 1 220px;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: 0 var(--s-3);
    height: var(--control);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--panel);
    color: var(--n-6);
    transition: border-color var(--fast);
  }
  .search:focus-within {
    border-color: var(--line-focus);
  }
  .search input {
    flex: 1;
    min-width: 0;
    background: none;
    border: none;
    outline: none;
    color: var(--n-8);
    font: inherit;
    font-size: var(--t-sm);
  }
  .search input::placeholder {
    color: var(--n-6);
  }

  /* Filtros y conmutadores */
  .filter {
    display: flex;
    gap: 2px;
    padding: 3px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    align-self: flex-start;
  }
  .filter.wrap {
    flex-wrap: wrap;
  }
  .filter button {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 28px;
    padding: 0 var(--s-3);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .filter button span {
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
  }
  .filter button:hover {
    color: var(--n-8);
  }
  .filter button[aria-pressed='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }

  /* Etiqueta de estado */
  .badge {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    padding: 2px var(--s-2);
    border-radius: var(--r-full);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    line-height: 18px;
    white-space: nowrap;
  }
  .badge.validated {
    color: var(--success);
    background: color-mix(in srgb, var(--success) 14%, transparent);
  }
  .badge.unverified {
    color: var(--warning);
    background: color-mix(in srgb, var(--warning) 14%, transparent);
  }
  .badge.false {
    color: var(--danger);
    background: var(--danger-soft);
  }

  /* Lista: tarjetas de ancho parecido, tres por fila como mucho. Con una o
     dos, los huecos se quedan vacíos en vez de estirarlas. */
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(
      auto-fill,
      minmax(max(230px, calc((100% - 2 * var(--s-3)) / 3)), 1fr)
    );
    gap: var(--s-3);
  }
  .list li {
    display: grid;
    min-width: 0;
  }
  .row {
    min-width: 0;
    min-height: 148px;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-4);
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    background: var(--panel);
    text-align: left;
    transition:
      border-color var(--fast),
      background var(--fast);
  }
  .row:hover {
    border-color: var(--line-strong);
    background: var(--n-2);
  }
  .row:active {
    background: var(--n-3);
  }
  .row-state {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .row-state.validated {
    color: var(--success);
  }
  .row-state.false {
    color: var(--danger);
  }
  .row-title {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    color: var(--n-8);
    font-size: var(--t-md);
    font-weight: var(--w-strong);
    line-height: 1.35;
    overflow-wrap: anywhere;
  }
  .excerpt {
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    color: var(--n-6);
    font-size: var(--t-sm);
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  /* Siempre abajo, para que las de una misma fila queden alineadas. */
  .row-foot {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    margin-top: auto;
    padding-top: var(--s-3);
    border-top: 1px solid var(--line);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .row-author {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--n-7);
  }
  .row-day {
    flex: none;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-1) var(--s-4);
    margin: 0;
    margin-top: var(--s-1);
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .row-talk {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
  }
  .row-talk.unread {
    color: var(--accent);
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-7) var(--s-4);
    text-align: center;
    color: var(--n-6);
  }
  .empty strong {
    color: var(--n-8);
  }
  .hint {
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-sm);
    line-height: 1.5;
  }
  .empty .hint {
    max-width: 44ch;
  }

  /* Barra del artículo */
  .back {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    padding: var(--s-1) var(--s-2);
    margin-left: calc(-1 * var(--s-2));
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .back:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .talk {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .talk:hover,
  .talk.on {
    background: var(--n-3);
    color: var(--n-8);
  }
  .talk.unread {
    color: var(--accent);
  }
  .talk.unread::after {
    content: '';
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
  }

  /* Artículo */
  article {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    min-width: 0;
  }
  h1 {
    margin: 0;
    font-size: var(--t-xl);
    font-weight: var(--w-strong);
    line-height: 1.2;
    color: var(--n-8);
    overflow-wrap: anywhere;
  }
  article > .meta {
    margin-top: calc(-1 * var(--s-1));
  }
  .verdict {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-3) var(--s-4);
    padding: var(--s-3) var(--s-4);
    border: 1px solid var(--line);
    border-left-width: 3px;
    border-radius: var(--r-md);
    background: var(--panel);
  }
  .verdict.validated {
    border-left-color: var(--success);
  }
  .verdict.unverified {
    border-left-color: var(--warning);
  }
  .verdict.false {
    border-left-color: var(--danger);
  }
  .verdict-text {
    flex: 1 1 260px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--s-1);
  }
  .verdict-text p {
    margin: 0;
    color: var(--n-7);
    font-size: var(--t-sm);
    line-height: 1.5;
  }
  .verdict-text .tally {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--s-4);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
  }
  .own {
    font-size: var(--t-xs);
  }
  .votes {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }
  .vote {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control);
    padding: 0 var(--s-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .vote:hover:not(:disabled) {
    background: var(--n-3);
    color: var(--n-8);
  }
  .vote:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
  .vote.up[aria-pressed='true'] {
    border-color: var(--success);
    background: color-mix(in srgb, var(--success) 14%, transparent);
    color: var(--success);
  }
  .vote.down[aria-pressed='true'] {
    border-color: var(--danger);
    background: var(--danger-soft);
    color: var(--danger);
  }

  /* En las casillas, lo que dice si está hecha solo se lee en voz alta. */
  .state {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  /* Notas al pie, bajo el artículo */
  .notes {
    margin: var(--s-2) 0 0;
    padding: var(--s-3) 0 0 var(--s-5);
    border-top: 1px solid var(--line);
    color: var(--n-6);
    font-size: var(--t-sm);
    line-height: 1.5;
    overflow-wrap: anywhere;
  }

  /* Editor */
  .editor {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .bar.top {
    flex: none;
    padding: var(--s-2) var(--s-4);
    border-bottom: 1px solid var(--line);
  }
  .bar.top .btn {
    height: 32px;
    padding: 0 var(--s-3);
    font-size: var(--t-sm);
  }
  .strip {
    flex: none;
    padding: var(--s-2) var(--s-4);
    border-bottom: 1px solid var(--line);
  }
  .title-input {
    width: 100%;
    padding: 0 0 var(--s-2);
    background: none;
    border: none;
    border-bottom: 1px solid var(--line);
    outline: none;
    color: var(--n-8);
    font: inherit;
    font-size: var(--t-xl);
    font-weight: var(--w-strong);
    line-height: 1.2;
    transition: border-color var(--fast);
  }
  .title-input:focus {
    border-bottom-color: var(--line-focus);
  }
  .title-input::placeholder {
    color: var(--n-6);
  }
  .notice {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    margin: 0;
    background: color-mix(in srgb, var(--warning) 12%, transparent);
    color: var(--warning);
    font-size: var(--t-sm);
    line-height: 1.5;
  }
  .notice :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .error {
    margin: 0;
    color: var(--danger);
    font-size: var(--t-sm);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .confirm p {
    margin: 0;
    color: var(--n-7);
    line-height: 1.5;
  }
</style>
