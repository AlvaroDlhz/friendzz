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
  import { blocks, titleKey, type Inline } from '../lib/wiki';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';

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
  let preview = $state(false);
  let busy = $state(false);
  let error = $state('');
  let deleting = $state<WikiArticle | null>(null);
  const ready = $derived(
    title.trim() !== '' && body.trim() !== '' && body.trim().length <= MAX_BODY,
  );
  const draft = $derived(preview ? blocks(body) : []);

  function startNew(withTitle = '') {
    title = withTitle;
    body = '';
    preview = false;
    error = '';
    editing = 'new';
  }

  function startEdit(target: WikiArticle) {
    title = target.title;
    body = target.body;
    preview = false;
    error = '';
    editing = target;
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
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

{#snippet spans(items: Inline[])}
  {#each items as item, i (i)}{#if item.kind === 'strong'}<strong>{item.text}</strong
      >{:else if item.kind === 'em'}<em>{item.text}</em>{:else if item.kind === 'code'}<code
        >{item.text}</code
      >{:else if item.kind === 'link'}<a
        href={item.url}
        onclick={(e) => {
          e.preventDefault();
          openLink(item.url);
        }}>{item.text}</a
      >{:else if item.kind === 'wiki'}<button
        type="button"
        class="wikilink"
        class:missing={!byTitle.has(titleKey(item.title))}
        title={byTitle.has(titleKey(item.title))
          ? t('Abrir «{title}»', { title: item.title })
          : t('Aún no existe. Pulsa para escribirlo.')}
        onclick={() => follow(item.title)}>{item.text}</button
      >{:else}{item.text}{/if}{/each}
{/snippet}

{#snippet rendered(list: ReturnType<typeof blocks>)}
  <div class="prose">
    {#each list as block, i (i)}
      {#if block.kind === 'heading'}
        {#if block.level === 1}<h2>{@render spans(block.items)}</h2>
        {:else if block.level === 2}<h3>{@render spans(block.items)}</h3>
        {:else}<h4>{@render spans(block.items)}</h4>{/if}
      {:else if block.kind === 'para'}
        <p>{@render spans(block.items)}</p>
      {:else if block.kind === 'list'}
        {#if block.ordered}
          <ol>
            {#each block.rows as row, j (j)}<li>{@render spans(row)}</li>{/each}
          </ol>
        {:else}
          <ul>
            {#each block.rows as row, j (j)}<li>{@render spans(row)}</li>{/each}
          </ul>
        {/if}
      {:else if block.kind === 'quote'}
        <blockquote>{@render spans(block.items)}</blockquote>
      {:else if block.kind === 'code'}
        <pre>{block.text}</pre>
      {:else}
        <hr />
      {/if}
    {/each}
  </div>
{/snippet}

<section class="wiki">
  <div class="inner">
    {#if editing}
      <!-- Escribir o cambiar un artículo -->
      <form class="editor" onsubmit={submit}>
        <div class="bar">
          <button type="button" class="back" onclick={() => (editing = null)}>
            <Icon name="chevronLeft" size={16} />
            {t('Cancelar')}
          </button>
          <span class="grow"></span>
          <div class="filter" role="group" aria-label={t('Cómo ver el artículo')}>
            <button type="button" aria-pressed={!preview} onclick={() => (preview = false)}>
              {t('Escribir')}
            </button>
            <button type="button" aria-pressed={preview} onclick={() => (preview = true)}>
              {t('Vista previa')}
            </button>
          </div>
        </div>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          class="title-input"
          aria-label={t('Título del artículo')}
          placeholder={t('Título del artículo')}
          spellcheck={spell.on}
          bind:value={title}
          maxlength="120"
          autocomplete="off"
          autofocus={editing === 'new'}
        />
        {#if preview}
          <div class="preview">
            {#if body.trim() === ''}
              <p class="hint">{t('Aún no has escrito nada.')}</p>
            {:else}
              {@render rendered(draft)}
            {/if}
          </div>
        {:else}
          <textarea
            class="input body-input"
            aria-label={t('Texto del artículo')}
            placeholder={t('Escribe aquí lo que sabes…')}
            spellcheck={spell.on}
            bind:value={body}
          ></textarea>
          <p class="hint format">
            {t('Formato')}: <code># {t('Título')}</code> <code>**{t('negrita')}**</code>
            <code>*{t('cursiva')}*</code> <code>- {t('lista')}</code>
            <code>[[{t('Otro artículo')}]]</code>
          </p>
        {/if}
        {#if body.trim().length > MAX_BODY}
          <p class="error" role="alert">
            {t('El artículo es demasiado largo: sobran {n} caracteres.', {
              n: body.trim().length - MAX_BODY,
            })}
          </p>
        {/if}
        {#if editing !== 'new' && (editing.up > 0 || editing.down > 0)}
          <p class="notice">
            <Icon name="alert" size={16} />
            {t('Al guardar, el artículo vuelve a estar sin validar: los votos eran para el texto anterior.')}
          </p>
        {/if}
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <div class="actions">
          <button class="btn primary" type="submit" disabled={!ready || busy}>
            {editing === 'new' ? t('Publicar artículo') : t('Guardar cambios')}
          </button>
        </div>
      </form>
    {:else if article}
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
                <span class="row-head">
                  <span class="row-title">{item.title}</span>
                  {@render badge(item.status)}
                </span>
                <span class="excerpt">{item.excerpt}</span>
                <span class="meta">
                  <span>
                    {item.mine ? t('Escrito por ti') : t('De {name}', { name: item.authorName })}
                  </span>
                  <span>{formatDay(item.edited)}</span>
                  {#if item.thread}
                    <span class="row-talk" class:unread={item.thread.unread > 0}>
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
    height: 36px;
    border: 1px solid var(--n-3);
    border-radius: var(--r-sm);
    background: var(--n-1);
    color: var(--n-6);
    transition: border-color var(--fast);
  }
  .search:focus-within {
    border-color: var(--accent);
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
    background: var(--n-1);
    border-radius: var(--r-sm);
    align-self: flex-start;
  }
  .filter.wrap {
    flex-wrap: wrap;
  }
  .filter button {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-3);
    border-radius: calc(var(--r-sm) - 2px);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: 600;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .filter button span {
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    opacity: 0.8;
  }
  .filter button:hover {
    color: var(--n-8);
  }
  .filter button[aria-pressed='true'] {
    background: var(--n-3);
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
    font-weight: 600;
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

  /* Lista */
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .row {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    padding: var(--s-3);
    border: 1px solid var(--n-3);
    border-radius: var(--r-md);
    background: var(--n-1);
    text-align: left;
    transition:
      border-color var(--fast),
      background var(--fast);
  }
  .row:hover {
    border-color: var(--n-5);
    background: var(--n-2);
  }
  .row:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .row-head {
    display: flex;
    align-items: flex-start;
    gap: var(--s-3);
  }
  .row-title {
    flex: 1;
    min-width: 0;
    font-weight: 600;
    color: var(--n-8);
    overflow-wrap: anywhere;
  }
  .excerpt {
    color: var(--n-7);
    font-size: var(--t-sm);
    line-height: 1.5;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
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
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    font-weight: 600;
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
    font-weight: 600;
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
    font-weight: 600;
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
    font-weight: 700;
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
    border: 1px solid var(--n-3);
    border-left-width: 3px;
    border-radius: var(--r-md);
    background: var(--n-1);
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
    height: 36px;
    padding: 0 var(--s-3);
    border: 1px solid var(--n-4);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-sm);
    font-weight: 600;
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .vote:hover:not(:disabled) {
    background: var(--n-3);
    color: var(--n-8);
  }
  .vote:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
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

  /* Texto del artículo */
  .prose {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    max-width: 68ch;
    color: var(--n-7);
    line-height: 1.6;
    overflow-wrap: anywhere;
  }
  .prose :global(*) {
    margin: 0;
  }
  .prose h2 {
    margin-top: var(--s-3);
    font-size: var(--t-lg);
    font-weight: 700;
    line-height: 1.25;
    color: var(--n-8);
  }
  .prose h3 {
    margin-top: var(--s-2);
    font-size: var(--t-md);
    font-weight: 700;
    color: var(--n-8);
  }
  .prose h4 {
    font-size: var(--t-sm);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--n-6);
  }
  .prose p,
  .prose blockquote {
    white-space: pre-line;
  }
  .prose strong {
    color: var(--n-8);
    font-weight: 600;
  }
  .prose ul,
  .prose ol {
    padding-left: var(--s-5);
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .prose blockquote {
    padding-left: var(--s-3);
    border-left: 3px solid var(--n-4);
    color: var(--n-6);
  }
  .prose code,
  .format code {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--n-3);
    font-family: var(--mono);
    font-size: 0.9em;
  }
  .prose pre {
    padding: var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-1);
    border: 1px solid var(--n-3);
    font-family: var(--mono);
    font-size: var(--t-sm);
    line-height: 1.5;
    overflow-x: auto;
    white-space: pre;
  }
  .prose hr {
    border: none;
    border-top: 1px solid var(--n-3);
  }
  .prose a,
  .wikilink {
    color: var(--accent);
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--accent) 40%, transparent);
    text-underline-offset: 2px;
  }
  .prose a:hover,
  .wikilink:hover {
    color: var(--accent-hover);
    text-decoration-color: currentColor;
  }
  .wikilink {
    display: inline;
    font: inherit;
    text-align: left;
    border-radius: 3px;
  }
  .wikilink.missing {
    color: var(--n-6);
    text-decoration-style: dashed;
    text-decoration-color: var(--n-5);
  }

  /* Editor */
  .editor {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  .title-input {
    width: 100%;
    padding: var(--s-2) 0;
    background: none;
    border: none;
    border-bottom: 1px solid var(--n-3);
    outline: none;
    color: var(--n-8);
    font: inherit;
    font-size: var(--t-xl);
    font-weight: 700;
    transition: border-color var(--fast);
  }
  .title-input:focus {
    border-bottom-color: var(--accent);
  }
  .title-input::placeholder {
    color: var(--n-5);
  }
  .body-input {
    width: 100%;
    min-height: 320px;
    resize: vertical;
    line-height: 1.6;
  }
  .preview {
    min-height: 320px;
    padding: var(--s-3) var(--s-4);
    border: 1px solid var(--n-3);
    border-radius: var(--r-sm);
    background: var(--n-1);
  }
  .format {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-1) var(--s-2);
    font-size: var(--t-xs);
  }
  .notice {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    margin: 0;
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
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
