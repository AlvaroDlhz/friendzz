<script lang="ts">
  // La wiki de un canal. Cualquier miembro escribe artículos; llegan «sin
  // validar» hasta que la mayoría los da por buenos, o los marca como
  // falsos. De cada artículo cuelga una conversación, y arriba hay un
  // buscador que mira títulos y textos.
  import { call, openLink, type WikiArticle, type WikiKind } from '../lib/api';
  import { copy, formatDay } from '../lib/format';
  import { t, tn } from '../lib/i18n.svelte';
  import { drafts, type Place } from '../lib/drafts.svelte';
  import { READY } from '../lib/ready';
  import {
    fileName,
    readSkill,
    size,
    summary,
    template,
  } from '../lib/skill';
  import { spell } from '../lib/spell.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import '../lib/wiki.css';
  import { blocks, FONTS, titleKey, type Block, type List, type Para, type Span } from '../lib/wiki';
  import Avatar from './Avatar.svelte';
  import ComposerMenu from './ComposerMenu.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import SkillEditor from './SkillEditor.svelte';
  import WikiEditor from './WikiEditor.svelte';

  type Status = WikiArticle['status'];
  const MAX_BODY = 20000;
  const MAX_TITLE = 120;
  const STATUS: Record<Status, { label: () => string; icon: string }> = {
    validated: { label: () => t('Validado'), icon: 'verified' },
    unverified: { label: () => t('Sin validar'), icon: 'unknown' },
    false: { label: () => t('Marcado como falso'), icon: 'alert' },
  };
  // De una skill no se dice si es verdad, sino si sirve. Los votos son los mismos.
  const SKILL_STATUS: typeof STATUS = {
    validated: { label: () => t('Recomendada'), icon: 'verified' },
    unverified: { label: () => t('Sin probar'), icon: 'unknown' },
    false: { label: () => t('No recomendada'), icon: 'alert' },
  };
  const statusOf = (item: WikiArticle) =>
    (item.kind === 'skill' ? SKILL_STATUS : STATUS)[item.status];

  const silenced = $derived(app.server?.silenced ?? false);
  const article = $derived(app.wikiOpen);

  // ── Lista y buscador ──────────────────────────────────────────────────
  let query = $state('');
  let filter = $state<Status | 'all'>('all');
  /** Lo que devolvió el buscador; `null` si no se está buscando. */
  let results = $state<WikiArticle[] | null>(null);
  const searching = $derived(query.trim() !== '');
  const found = $derived(searching ? (results ?? []) : app.wiki);
  /** Artículos, skills o todo. Solo se elige si hay alguna skill. */
  let only = $state<WikiKind | 'all'>('all');
  const anySkill = $derived(app.wiki.some((w) => w.kind === 'skill'));
  const kindShown = $derived(anySkill ? only : 'all');
  const base = $derived(
    kindShown === 'all' ? found : found.filter((w) => (w.kind === 'skill') === (kindShown === 'skill')),
  );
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

  // ── Lo que se está escribiendo ────────────────────────────────────────
  /** El artículo que se está escribiendo (`'new'`) o cambiando. */
  let editing = $state<WikiArticle | 'new' | null>(null);
  let editKind = $state<WikiKind>('article');
  let body = $state('');
  /** La skill que se escribe, leída de su propio texto: de ahí sale el título. */
  const written = $derived(readSkill(editKind === 'skill' ? body : ''));

  // ── Leer ──────────────────────────────────────────────────────────────
  const skill = $derived(article?.kind === 'skill' ? readSkill(article.body) : null);
  const content = $derived(
    // Con una skill a medias, lo que se pinta es su vista previa.
    editing && editKind === 'skill'
      ? blocks(written.body)
      : article
        ? blocks(skill ? skill.body : article.body)
        : [],
  );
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
    // En una vista previa, un enlace no puede llevarse lo que se escribe.
    if (editing) return;
    const id = byTitle.get(titleKey(title));
    if (id) open(id);
    else if (!silenced) startNew(title);
  }

  function talk(target: WikiArticle) {
    app.openWikiThread(target).catch((e) => app.notify(errorText(e), 'error'));
  }

  // ── Escribir ──────────────────────────────────────────────────────────
  let title = $state('');
  let busy = $state(false);
  let error = $state('');
  let deleting = $state<WikiArticle | null>(null);
  /** Cuántos caracteres sobran. Una skill se guarda sin recortar nada. */
  const extra = $derived((editKind === 'skill' ? size(body) : body.trim().length) - MAX_BODY);
  const longName = $derived(size(written.name) > MAX_TITLE);
  const ready = $derived(
    body.trim() !== '' &&
      extra <= 0 &&
      (editKind === 'skill' ? written.name !== '' && !longName : title.trim() !== ''),
  );

  // ── Borradores ──────────────────────────────────────────────
  /** El canal donde se empezó: es donde se guarda el borrador. */
  let draftPlace: Place | null = null;
  let restored = $state(false);
  /** Cambia cuando el texto no viene de teclear: el editor empieza de nuevo. */
  let version = $state(0);
  /** De cuándo es el texto publicado del que se partió. */
  let basis = $state<number | null>(null);
  /** El título con el que se empezó un artículo nuevo. */
  let firstTitle = '';

  interface Unsent {
    title?: string;
    body: string;
    basis?: number | null;
  }

  function placeOf(target: WikiArticle | 'new', kind: WikiKind): Place | null {
    const place = app.place(target === 'new' ? null : target.id);
    return place && { ...place, kind };
  }

  function unsent(target: WikiArticle | 'new', kind: WikiKind): Unsent | null {
    const place = placeOf(target, kind);
    const text = place && drafts.get(place)?.text;
    if (!text) return null;
    try {
      return JSON.parse(text) as Unsent;
    } catch {
      return null;
    }
  }

  /** Lo nuevo que se quedó a medias en este canal. */
  const pending = $derived(
    editing
      ? []
      : (['article', 'skill'] as const).filter(
          (kind) => (kind === 'article' || READY.skills) && unsent('new', kind),
        ),
  );
  /** Cambios a medias del artículo que se está leyendo. */
  const changing = $derived(!editing && !!article?.mine && !!unsent(article, article.kind));

  /** Lo publicado ha cambiado desde que se empezó a escribir. */
  const clash = $derived.by(() => {
    if (busy || !editing || editing === 'new' || basis === null) return null;
    const { id } = editing;
    const now = app.wiki.find((w) => w.id === id);
    return now && now.edited > basis ? now : null;
  });

  /** Guarda lo escrito, o nada si está como al empezar. */
  function keep() {
    if (!draftPlace || !editing) return;
    const same =
      editing === 'new'
        ? editKind === 'skill'
          ? body === template()
          : body.trim() === '' && (title.trim() === '' || title === firstTitle)
        : body === editing.body && (editKind === 'skill' || title === editing.title);
    drafts.putText(draftPlace, same ? '' : JSON.stringify({ title, body, basis }));
  }

  function write(text: string) {
    body = text;
    keep();
  }

  function begin(target: WikiArticle | 'new', kind: WikiKind, withTitle = '') {
    draftPlace = placeOf(target, kind);
    const draft = unsent(target, kind);
    firstTitle = withTitle;
    title = draft?.title ?? (target === 'new' ? withTitle : target.title);
    body = draft?.body ?? (target !== 'new' ? target.body : kind === 'skill' ? template() : '');
    basis = target === 'new' ? null : (draft?.basis ?? target.edited);
    restored = draft !== null;
    error = '';
    editKind = kind;
    editing = target;
    version++;
  }

  /** Tira el borrador y vuelve a lo publicado, o a empezar. */
  function startOver() {
    if (!editing) return;
    const target = editing;
    if (draftPlace) drafts.putText(draftPlace, '');
    begin(target, editKind, firstTitle);
  }

  /** Se sigue con lo propio: al guardar, sustituirá a lo publicado ahora. */
  function keepMine() {
    if (!clash) return;
    basis = clash.edited;
    keep();
  }

  async function takeTheirs() {
    const chat = app.chatId;
    const id = clash?.id;
    if (!id || !chat || busy) return;
    busy = true;
    try {
      const now = await call<WikiArticle>('wikiArticle', { chat, id });
      if (draftPlace) drafts.putText(draftPlace, '');
      begin(now, now.kind);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  const excerptOf = (item: WikiArticle) =>
    item.kind === 'skill' ? summary(item.excerpt) : item.excerpt.trim();

  let adding = $state<HTMLElement | null>(null);
  const NEW = $derived([
    {
      id: 'article',
      icon: 'wiki',
      label: t('Nuevo artículo'),
      hint: t('Para contar algo a los demás, con formato'),
    },
    {
      id: 'skill',
      icon: 'code',
      label: t('Nueva skill'),
      hint: t('Instrucciones en Markdown para reutilizar en tus proyectos'),
    },
  ]);

  async function copySkill(item: WikiArticle) {
    if (await copy(item.body)) app.notify(t('Skill copiada'));
    else app.notify(t('No se pudo copiar'), 'error');
  }

  function download(item: WikiArticle) {
    const url = URL.createObjectURL(new Blob([item.body], { type: 'text/markdown;charset=utf-8' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = fileName(item.title);
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  }

  function startNew(withTitle = '') {
    begin('new', 'article', withTitle);
  }

  function startEdit(target: WikiArticle) {
    begin(target, target.kind);
  }

  async function save() {
    if (!ready || busy || !editing || clash) return;
    busy = true;
    error = '';
    try {
      const isSkill = editKind === 'skill';
      const name = isSkill ? written.name : title.trim();
      const text = isSkill ? body : body.trim();
      if (editing === 'new') await app.addWikiArticle(name, text, editKind);
      else await app.editWikiArticle(editing.id, name, text);
      if (draftPlace) drafts.putText(draftPlace, '');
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

{#snippet badge(item: WikiArticle)}
  <span class="badge {item.status}">
    <Icon name={statusOf(item).icon} size={14} />
    {statusOf(item).label()}
  </span>
{/snippet}

<!-- El estado en una tarjeta: casi todas están sin validar, así que solo
     destaca lo que ya tiene veredicto. Si va camino de tenerlo, cuánto lleva. -->
{#snippet state(item: WikiArticle)}
  {@const ahead = item.up - item.down}
  <span class="row-state {item.status}">
    <Icon name={statusOf(item).icon} size={14} />
    {statusOf(item).label()}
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
      {#snippet start()}
        <button
          type="button"
          class="back"
          onclick={() => (editing = null)}
          title={t('Salir. El borrador se queda guardado')}
          aria-label={t('Salir')}
        >
          <Icon name="chevronLeft" size={16} />
          <span class="back-text">{t('Salir')}</span>
        </button>
      {/snippet}
      {#snippet end()}
        {@const label =
          editing !== 'new'
            ? t('Guardar cambios')
            : editKind === 'skill'
              ? t('Publicar skill')
              : t('Publicar artículo')}
        <button
          class="btn primary publish"
          type="button"
          disabled={!ready || busy || !!clash}
          onclick={save}
          title={label}
          aria-label={label}
        >
          <!-- La corta, solo cuando la fila no da para más. -->
          <span class="long">{label}</span>
          <span class="short">{editing === 'new' ? t('Publicar') : t('Guardar')}</span>
        </button>
      {/snippet}
      {#snippet notice()}
        {#if clash}
          <p class="strip notice" role="alert">
            <Icon name="alert" size={16} />
            <span>
              {editKind === 'skill'
                ? t('Esta skill ha cambiado mientras escribías. Elige con qué seguir antes de guardar.')
                : t('Este artículo ha cambiado mientras escribías. Elige con qué seguir antes de guardar.')}
              <span class="choices">
                <button type="button" class="over" onclick={keepMine}>{t('Seguir con lo mío')}</button>
                <button type="button" class="over" onclick={takeTheirs}>
                  {t('Descartar lo mío y usar lo publicado')}
                </button>
              </span>
            </span>
          </p>
        {:else if restored}
          <p class="strip notice">
            <Icon name="notes" size={16} />
            {t('Has vuelto a tu borrador.')}
            <button type="button" class="over" onclick={startOver}>
              {editing === 'new' ? t('Empezar de cero') : t('Volver a lo publicado')}
            </button>
          </p>
        {/if}
        {#if error || extra > 0}
          <p class="strip error" role="alert">
            {error ||
              (editKind === 'skill'
                ? t('La skill es demasiado larga: sobran {n} caracteres.', { n: extra })
                : t('El artículo es demasiado largo: sobran {n} caracteres.', { n: extra }))}
          </p>
        {:else if editKind === 'skill' && longName}
          <p class="strip error" role="alert">
            {t('El nombre es demasiado largo: caben {n} caracteres.', { n: MAX_TITLE })}
          </p>
        {:else if editKind === 'skill' && written.name === ''}
          <p class="strip notice">
            <Icon name="pencil" size={16} />
            {t('Para publicarla, ponle nombre en la cabecera, detrás de «name:».')}
          </p>
        {:else if editing && editing !== 'new' && (editing.up > 0 || editing.down > 0)}
          <p class="strip notice">
            <Icon name="alert" size={16} />
            {editKind === 'skill'
              ? t('Al guardar, la skill vuelve a estar sin probar: los votos eran para el texto anterior.')
              : t('Al guardar, el artículo vuelve a estar sin validar: los votos eran para el texto anterior.')}
          </p>
        {/if}
      {/snippet}
      {#if editKind === 'skill'}
        {#key version}
          <SkillEditor value={body} onchange={write} limit={MAX_BODY} {start} {end} {notice}>
            {#snippet preview()}
              <h1 class="skill-name" class:none={!written.name}>{written.name || t('Sin nombre')}</h1>
              {#if written.description}<p class="skill-about">{written.description}</p>{/if}
              {@render rendered(content)}
            {/snippet}
          </SkillEditor>
        {/key}
      {:else}
      {#key version}
      <WikiEditor
        {start}
        {end}
        {notice}
        value={body}
        onchange={write}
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
            oninput={keep}
            onkeydown={titleKeys}
            maxlength={MAX_TITLE}
            autocomplete="off"
            autofocus={editing === 'new'}
          />
        {/snippet}
      </WikiEditor>
      {/key}
      {/if}
    </div>
  {:else}
  <div class="inner" class:wide={!article}>
    {#if article}
      <!-- Leer un artículo -->
      <div class="bar">
        <button class="back" onclick={() => app.closeWikiArticle()}>
          <Icon name="chevronLeft" size={16} />
          {anySkill ? t('Toda la wiki') : t('Todos los artículos')}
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
      {#if changing && !silenced}
        <div class="resume">
          <Icon name="pencil" size={16} />
          <p>{t('Dejaste cambios a medias.')}</p>
          <button class="btn quiet" onclick={() => startEdit(article)}>{t('Seguir escribiendo')}</button>
        </div>
      {/if}

      <article>
        <h1>{article.title}</h1>
        {#if skill?.description}<p class="skill-about">{skill.description}</p>{/if}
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
            {@render badge(article)}
            <p>
              {#if skill && article.status === 'validated'}
                {t('La mayoría la recomienda.')}
              {:else if skill && article.status === 'false'}
                {t('A la mayoría no le sirvió. Revísala antes de usarla.')}
              {:else if skill}
                {tn(
                  article.need - lead,
                  'Todavía la ha probado poca gente. Falta {n} recomendación más.',
                  'Todavía la ha probado poca gente. Faltan {n} recomendaciones más.',
                )}
              {:else if article.status === 'validated'}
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
              <span>
                {skill
                  ? tn(article.up, '{n} persona la recomienda', '{n} personas la recomiendan')
                  : tn(article.up, '{n} persona lo valida', '{n} personas lo validan')}
              </span>
              <span>
                {skill
                  ? tn(article.down, 'a {n} no le sirvió', 'a {n} no les sirvió')
                  : tn(article.down, '{n} lo marca como falso', '{n} lo marcan como falso')}
              </span>
            </p>
          </div>
          {#if article.mine}
            <p class="hint own">{skill
              ? t('Es tuya: la recomiendan los demás.')
              : t('Es tuyo: lo validan los demás.')}</p>
          {:else}
            <div class="votes">
              <button
                class="vote up"
                aria-pressed={article.myVote === 1}
                disabled={voting || silenced}
                onclick={() => vote('up')}
              >
                <Icon name="check" size={16} />
                {skill
                  ? article.myVote === 1
                    ? t('La recomiendas')
                    : t('Recomendar')
                  : article.myVote === 1
                    ? t('Lo validas')
                    : t('Validar')}
              </button>
              <button
                class="vote down"
                aria-pressed={article.myVote === -1}
                disabled={voting || silenced}
                onclick={() => vote('down')}
              >
                <Icon name="alert" size={16} />
                {skill
                  ? article.myVote === -1
                    ? t('No te sirvió')
                    : t('No me sirvió')
                  : article.myVote === -1
                    ? t('Lo marcas como falso')
                    : t('Marcar como falso')}
              </button>
            </div>
          {/if}
        </div>

        {#if skill}
          <div class="use">
            <button class="btn primary" onclick={() => copySkill(article)}>
              <Icon name="copy" size={16} />
              {t('Copiar skill')}
            </button>
            <button class="btn quiet" onclick={() => download(article)}>
              <Icon name="download" size={16} />
              {t('Descargar .md')}
            </button>
          </div>
        {/if}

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
          {#if READY.skills}
            <button
              class="btn primary add"
              onclick={(e) => (adding = adding ? null : e.currentTarget)}
              title={t('Crear en la wiki')}
              aria-label={t('Crear en la wiki')}
              aria-haspopup="menu"
              aria-expanded={adding !== null}
            >
              <Icon name="plus" size={18} />
            </button>
          {:else}
            <button class="btn primary" onclick={() => startNew()}>
              <Icon name="plus" size={16} />
              {t('Nuevo artículo')}
            </button>
          {/if}
        {/if}
      </div>
      {#if adding}
        <ComposerMenu
          title={t('Crear')}
          options={NEW}
          anchor={adding}
          end
          onpick={(option) => (option.id === 'skill' ? begin('new', 'skill') : startNew())}
          onclose={() => (adding = null)}
        />
      {/if}

      {#if !silenced}
        {#each pending as kind (kind)}
          <div class="resume">
            <Icon name={kind === 'skill' ? 'code' : 'wiki'} size={16} />
            <p>
              {kind === 'skill' ? t('Dejaste una skill a medias.') : t('Dejaste un artículo a medias.')}
            </p>
            <button class="btn quiet" onclick={() => begin('new', kind)}>{t('Seguir escribiendo')}</button>
          </div>
        {/each}
      {/if}

      {#if anySkill || base.length > 0}
      <div class="filters">
      {#if anySkill}
        <div class="filter" role="group" aria-label={t('Qué ver en la wiki')}>
          {#each [['all', t('Todo')], ['article', t('Artículos')], ['skill', t('Skills')]] as const as [id, label] (id)}
            <button aria-pressed={only === id} onclick={() => (only = id)}>{label}</button>
          {/each}
        </div>
      {/if}

      {#if base.length > 0}
        <div class="filter wrap" role="group" aria-label={t('Qué artículos ver')}>
          <button aria-pressed={filter === 'all'} onclick={() => (filter = 'all')}>
            {t('Todos')} <span>{base.length}</span>
          </button>
          <button aria-pressed={filter === 'validated'} onclick={() => (filter = 'validated')}>
            {kindShown === 'skill' ? t('Recomendadas') : t('Validados')} <span>{counts.validated}</span>
          </button>
          <button aria-pressed={filter === 'unverified'} onclick={() => (filter = 'unverified')}>
            {kindShown === 'skill' ? t('Sin probar') : t('Sin validar')} <span>{counts.unverified}</span>
          </button>
          {#if counts.false > 0 || filter === 'false'}
            <button aria-pressed={filter === 'false'} onclick={() => (filter = 'false')}>
              {kindShown === 'skill' ? t('No recomendadas') : t('Falsos')} <span>{counts.false}</span>
            </button>
          {/if}
        </div>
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
            <p class="hint">{anySkill
                ? t('Prueba con otras palabras.')
                : t('Prueba con otras palabras, o escribe tú ese artículo.')}</p>
          {:else if app.wiki.length > 0}
            <strong>{anySkill ? t('No hay nada así') : t('No hay artículos así')}</strong>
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
                <span class="row-top">
                  {@render state(item)}
                  {#if item.kind === 'skill'}
                    <span class="mark"><Icon name="code" size={14} />{t('Skill')}</span>
                  {/if}
                </span>
                <span class="row-title">{item.title}</span>
                {#if excerptOf(item)}<span class="excerpt">{excerptOf(item)}</span>{/if}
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
  <Modal
    title={deleting.kind === 'skill' ? t('¿Quitar esta skill?') : t('¿Quitar este artículo?')}
    onclose={() => (deleting = null)}>
    <div class="confirm">
      <p>
        {t('Se quitará «{title}» para todos, con su conversación. No se puede deshacer.', {
          title: deleting.title,
        })}
      </p>
      <div class="actions">
        <button class="btn quiet" onclick={() => (deleting = null)}>{t('Cancelar')}</button>
        <button class="btn danger" onclick={remove} disabled={busy}>
          {deleting.kind === 'skill' ? t('Quitar skill') : t('Quitar artículo')}
        </button>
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
  /* Los dos filtros comparten fila mientras quepan. */
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2) var(--s-3);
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
  .btn.publish {
    height: 28px;
    padding: 0 var(--s-3);
    font-size: var(--t-sm);
  }
  .publish .short,
  :global(:is([data-tight='4'], [data-tight='5'])) .publish .long {
    display: none;
  }
  :global(:is([data-tight='4'], [data-tight='5'])) .publish .short {
    display: inline;
  }
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-1) var(--s-4);
    margin-top: var(--s-1);
  }
  .strip .choices .over {
    margin-left: 0;
  }
  .strip .over {
    margin-left: var(--s-1);
    color: var(--n-8);
    font-weight: var(--w-strong);
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .skill-name {
    margin: 0 0 var(--s-2);
    color: var(--n-8);
    font-size: var(--t-xl);
    font-weight: var(--w-strong);
    line-height: 1.2;
    overflow-wrap: anywhere;
  }
  .skill-name.none {
    color: var(--n-5);
  }
  .skill-about {
    margin: 0 0 var(--s-4);
    color: var(--n-6);
    overflow-wrap: anywhere;
  }
  .use {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
    margin: var(--s-4) 0;
  }
  .add {
    width: var(--control);
    padding: 0;
    justify-content: center;
  }
  .resume {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    color: var(--n-7);
    font-size: var(--t-sm);
  }
  .resume p {
    flex: 1;
    margin: 0;
  }
  .row-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-2);
  }
  .mark {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    padding: 1px var(--s-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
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
