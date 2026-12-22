<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Todo lo adjunto en un chat: fotos y vídeos en columnas, archivos y
  // enlaces en lista.
  // El listado lo da el nodo sobre el historial entero, por páginas.
  import { untrack } from 'svelte';
  import { openLink, type FileInfo, type LinkItem, type Message } from '../lib/api';
  import { download, formatSize, save, transfers } from '../lib/files.svelte';
  import { formatDay, formatTime } from '../lib/format';
  import {
    app,
    LINK_PAGE,
    MEDIA_PAGE,
    message as errorText,
    type MediaKind,
  } from '../lib/state.svelte';
  import FileGlyph from './FileGlyph.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';
  import MediaViewer from './MediaViewer.svelte';

  let { onjump }: { onjump: (messageId: string) => void } = $props();

  const KINDS: { kind: MediaKind; label: () => string; icon: string; count: () => number }[] = [
    { kind: 'image', label: () => t('Fotos'), icon: 'image', count: () => app.mediaCounts.images },
    { kind: 'video', label: () => t('Vídeos'), icon: 'video', count: () => app.mediaCounts.videos },
    { kind: 'file', label: () => t('Archivos'), icon: 'file', count: () => app.mediaCounts.files },
    { kind: 'link', label: () => t('Enlaces'), icon: 'link', count: () => app.mediaCounts.links },
  ];
  // Frases enteras por tipo: en otros idiomas no basta con cambiar una palabra.
  const searchIn = (k: MediaKind) =>
    k === 'image'
      ? t('Buscar en fotos')
      : k === 'video'
        ? t('Buscar en vídeos')
        : k === 'file'
          ? t('Buscar en archivos')
          : t('Buscar en enlaces');
  const noMatch = (k: MediaKind, query: string) =>
    k === 'image'
      ? t('Nada coincide con «{query}» en fotos.', { query })
      : k === 'video'
        ? t('Nada coincide con «{query}» en vídeos.', { query })
        : k === 'file'
          ? t('Nada coincide con «{query}» en archivos.', { query })
          : t('Nada coincide con «{query}» en enlaces.', { query });
  const noneYet = (k: MediaKind) =>
    k === 'image'
      ? t('Aún no hay fotos en este chat.')
      : k === 'video'
        ? t('Aún no hay vídeos en este chat.')
        : k === 'file'
          ? t('Aún no hay archivos en este chat.')
          : t('Aún no hay enlaces en este chat.');
  /** Ancho mínimo de una columna del feed. */
  const COLUMN = 220;

  // Se empieza por lo primero que haya.
  let kind = $state<MediaKind>(KINDS.find((k) => k.count() > 0)?.kind ?? 'image');
  let typed = $state('');
  /** Lo buscado, un momento después de dejar de escribir. */
  let query = $state('');
  let items = $state<Message[]>([]);
  /** Lo mismo para la pestaña de enlaces, que no lista mensajes. */
  let links = $state<LinkItem[]>([]);
  const shown = $derived(kind === 'link' ? links.length : items.length);
  let loading = $state(true);
  let hasMore = $state(false);
  let failed = $state('');
  let viewing = $state<FileInfo | null>(null);
  let saving = $state<string | null>(null);
  let width = $state(0);
  let scroller = $state<HTMLDivElement>();
  /** Cada carga lleva su número; las respuestas de una anterior se descartan. */
  let round = 0;

  $effect(() => {
    const text = typed.trim();
    if (text === untrack(() => query)) return;
    const timer = setTimeout(() => (query = text), 200);
    return () => clearTimeout(timer);
  });

  // Se carga de nuevo al cambiar de tipo o de búsqueda, y también cuando
  // llega o se borra un adjunto.
  $effect(() => {
    void app.mediaVersion;
    const [k, q] = [kind, query];
    untrack(() => void load(k, q));
  });

  async function load(k: MediaKind, q: string) {
    const mine = ++round;
    loading = true;
    failed = '';
    try {
      if (k === 'link') {
        const page = await app.links(q);
        if (mine !== round) return;
        links = page;
        hasMore = page.length >= LINK_PAGE;
        return;
      }
      const page = await app.media(k, q);
      if (mine !== round) return;
      items = page;
      hasMore = page.length === MEDIA_PAGE;
    } catch (e) {
      if (mine !== round) return;
      items = [];
      links = [];
      hasMore = false;
      failed = errorText(e);
    } finally {
      if (mine === round) loading = false;
    }
  }

  async function more() {
    if (loading || !hasMore || shown === 0) return;
    const mine = ++round;
    loading = true;
    try {
      if (kind === 'link') {
        const page = await app.links(query, links[links.length - 1].ts);
        if (mine !== round) return;
        links = [...links, ...page];
        hasMore = page.length >= LINK_PAGE;
        return;
      }
      const page = await app.media(kind, query, items[items.length - 1].ts);
      if (mine !== round) return;
      const known = new Set(items.map((m) => m.id));
      items = [...items, ...page.filter((m) => !known.has(m.id))];
      hasMore = page.length === MEDIA_PAGE;
    } catch (e) {
      if (mine === round) app.notify(errorText(e), 'error');
    } finally {
      if (mine === round) loading = false;
    }
  }

  function nearEnd() {
    return !!scroller && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 600;
  }
  // Si lo cargado no llena la vista, se sigue pidiendo sin esperar al scroll.
  $effect(() => {
    void shown;
    if (!loading && hasMore && nearEnd()) void more();
  });

  function pick(k: MediaKind) {
    if (k === kind) return;
    items = [];
    links = [];
    kind = k;
    scroller?.scrollTo({ top: 0 });
  }

  const isReady = (f: FileInfo) => f.ready || transfers[f.id]?.state === 'ready';
  const percent = (f: FileInfo) => {
    const moving = transfers[f.id];
    return moving && moving.size > 0 ? Math.round((moving.done / moving.size) * 100) : 0;
  };
  const isDownloading = (f: FileInfo) => !isReady(f) && transfers[f.id]?.state === 'downloading';
  const when = (ts: number) => `${formatDay(ts)}, ${formatTime(ts)}`;

  function fetchFile(f: FileInfo) {
    download(f).catch((e) => app.notify(errorText(e), 'error'));
  }

  function open(f: FileInfo) {
    if (isReady(f)) viewing = f;
    else if (!isDownloading(f)) fetchFile(f);
  }

  async function saveAs(f: FileInfo) {
    if (saving) return;
    if (!isReady(f)) {
      if (!isDownloading(f)) fetchFile(f);
      return;
    }
    saving = f.id;
    try {
      if (await save(f)) app.notify(t('Archivo guardado'));
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      saving = null;
    }
  }

  /** Lo que el visor puede recorrer: lo ya descargado de esta lista. */
  const viewable = $derived(
    kind === 'file' ? [] : items.flatMap((m) => (m.file && isReady(m.file) ? [m.file] : [])),
  );

  const ratio = (f: FileInfo) =>
    f.width > 0 && f.height > 0 ? Math.min(2.2, Math.max(0.5, f.width / f.height)) : 1;

  const across = $derived(Math.max(2, Math.floor((width + 12) / (COLUMN + 12))));
  /**
   * Reparto en columnas: cada pieza va a la más corta en ese momento, así
   * el orden se lee de arriba abajo y no cambia al cargar más.
   */
  function spread<T>(list: T[], shape: (one: T) => number): T[][] {
    const cols: T[][] = Array.from({ length: across }, () => []);
    const heights = new Array<number>(across).fill(0);
    for (const one of list) {
      let to = 0;
      for (let i = 1; i < across; i++) if (heights[i] < heights[to] - 0.001) to = i;
      cols[to].push(one);
      heights[to] += 1 / shape(one) + 0.05;
    }
    return cols;
  }
  const columns = $derived(spread(items.filter((m) => m.file), (m) => ratio(m.file!)));

  /** Cuántos hay de este tipo, que se sabe antes de pedirlos. */
  const total = $derived(KINDS.find((k) => k.kind === kind)?.count() ?? 0);
  /**
   * La silueta del feed: tantas piezas como habrá y, de las que ya están en la
   * conversación, con sus proporciones. Así no se mueven al llegar.
   */
  const expected = $derived.by(() => {
    const known = app.messages.flatMap((m) => (m.file?.kind === kind ? [ratio(m.file)] : [])).reverse();
    return spread(Array.from({ length: Math.min(total, 30) }, (_, i) => known[i] ?? 1), (r) => r);
  });
</script>

<section class="media-view">
  <div class="bar">
    <div class="kinds" role="tablist" aria-label={t('Tipo de adjunto')}>
      {#each KINDS as k (k.kind)}
        <button
          role="tab"
          aria-selected={kind === k.kind}
          disabled={k.count() === 0}
          onclick={() => pick(k.kind)}
        >
          <Icon name={k.icon} size={16} />
          {k.label()}
          <span class="count">{k.count()}</span>
        </button>
      {/each}
    </div>
    <span class="grow"></span>
    <div class="filter">
      <Icon name="search" size={16} />
      <input
        type="text"
        bind:value={typed}
        placeholder={searchIn(kind)}
        aria-label={searchIn(kind)}
        spellcheck="false"
        onkeydown={(e) => {
          if (e.key === 'Escape' && typed) {
            typed = '';
            e.stopPropagation();
          }
        }}
      />
      {#if typed}
        <button class="icon-btn" onclick={() => (typed = '')} title={t('Borrar')} aria-label={t('Borrar búsqueda')}>
          <Icon name="x" size={14} />
        </button>
      {/if}
    </div>
  </div>

  <div
    class="scroll"
    bind:this={scroller}
    onscroll={() => {
      if (nearEnd()) void more();
    }}
  >
    <div class="inner" bind:clientWidth={width}>
      {#if failed}
        <div class="state">
          <p>{t('No se pudo cargar: {reason}', { reason: failed })}</p>
          <button class="btn quiet" onclick={() => load(kind, query)}>{t('Reintentar')}</button>
        </div>
      {:else if shown === 0 && loading}
        {#if total === 0}
          <Skeleton shape="blank" />
        {:else if kind === 'link' || kind === 'file'}
          <Skeleton shape="files" count={Math.min(total, 6)} />
        {:else}
          <Skeleton shape="feed" tiles={expected} />
        {/if}
      {:else if shown === 0}
        <div class="state">
          {#if query}
            <p>{noMatch(kind, query)}</p>
            <button class="btn quiet" onclick={() => (typed = '')}>{t('Quitar búsqueda')}</button>
          {:else}
            <p>{noneYet(kind)}</p>
          {/if}
        </div>
      {:else if kind === 'link'}
        <ul class="files">
          {#each links as item (item.message + item.link.url)}
            {@const link = item.link}
            <li class="file link">
              {#if link.image}
                <img class="shot-small" src={link.image} alt="" draggable="false" loading="lazy" />
              {:else}
                <span class="glyph"><Icon name="link" size={20} /></span>
              {/if}
              <span class="info">
                <span class="name" title={link.url}>{link.title || link.url}</span>
                {#if link.description}<span class="about">{link.description}</span>{/if}
                <span class="sub">
                  {link.site || link.host} · {item.mine ? t('Tú') : item.authorName} · {when(item.ts)}
                </span>
              </span>
              <button class="btn quiet" onclick={() => onjump(item.message)}>{t('Ir al mensaje')}</button>
              <button class="btn quiet" onclick={() => openLink(link.url)} title={link.url}>
                <Icon name="link" size={16} />
                {t('Abrir')}
              </button>
            </li>
          {/each}
        </ul>
      {:else if kind === 'file'}
        <ul class="files">
          {#each items as m (m.id)}
            {@const f = m.file}
            {#if f}
              <li class="file">
                <FileGlyph name={f.name} busy={isDownloading(f) || saving === f.id} />
                <span class="info">
                  <span class="name" title={f.name}>{f.name}</span>
                  <span class="sub">
                    {formatSize(f.size)} · {m.mine ? t('Tú') : m.authorName} · {when(m.ts)}
                    {#if isDownloading(f)}· {t('Descargando… {percent} %', { percent: percent(f) })}{/if}
                  </span>
                  {#if m.text}<span class="caption">{m.text}</span>{/if}
                </span>
                <button class="btn quiet" onclick={() => onjump(m.id)}>{t('Ir al mensaje')}</button>
                <button
                  class="btn quiet"
                  onclick={() => saveAs(f)}
                  disabled={isDownloading(f) || saving === f.id}
                >
                  <Icon name="download" size={16} />
                  {isReady(f) ? t('Guardar como…') : t('Descargar')}
                </button>
              </li>
            {/if}
          {/each}
        </ul>
      {:else}
        <div class="feed">
          {#each columns as col, i (i)}
            <div class="col">
              {#each col as m (m.id)}
                {@const f = m.file}
                {#if f}
                  <div class="tile" style:aspect-ratio={ratio(f)}>
                    <button
                      class="shot"
                      onclick={() => open(f)}
                      disabled={isDownloading(f)}
                      aria-label={isReady(f)
                        ? kind === 'video'
                          ? t('Reproducir {name}', { name: f.name })
                          : t('Ver {name}', { name: f.name })
                        : t('Descargar {name}', { name: f.name })}
                    >
                      {#if f.thumb && (f.trusted || isReady(f))}
                        <img src={f.thumb} alt="" draggable="false" loading="lazy" />
                      {:else}
                        <span class="blank"><Icon name={f.kind} size={28} /></span>
                      {/if}
                      {#if isDownloading(f)}
                        <span class="veil"><span class="spinner"></span>{percent(f)} %</span>
                      {:else if !isReady(f)}
                        <span class="veil">
                          <span class="badge"><Icon name="download" size={18} /></span>
                          {formatSize(f.size)}
                        </span>
                      {:else if kind === 'video'}
                        <span class="badge center"><Icon name="play" size={18} /></span>
                      {/if}
                    </button>
                    <div class="meta">
                      <span class="who">
                        <span class="author">{m.mine ? t('Tú') : m.authorName}</span>
                        <span class="date">{when(m.ts)}</span>
                      </span>
                      <button
                        class="icon-btn"
                        onclick={() => onjump(m.id)}
                        title={t('Ir al mensaje')}
                        aria-label={t('Ir al mensaje de {name}', { name: f.name })}
                      >
                        <Icon name="message" size={16} />
                      </button>
                    </div>
                  </div>
                {/if}
              {/each}
            </div>
          {/each}
        </div>
      {/if}
      {#if shown > 0 && loading}
        <div class="more">
          {#if kind === 'link' || kind === 'file'}
            <Skeleton shape="files" count={2} />
          {:else}
            <Skeleton shape="feed" tiles={columns.map(() => [1])} />
          {/if}
        </div>
      {/if}
    </div>
  </div>
</section>

{#if viewing}
  <MediaViewer
    file={viewing}
    files={viewable}
    onchange={(f) => (viewing = f)}
    onclose={() => (viewing = null)}
  />
{/if}

<style>
  .media-view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--canvas);
    animation: fade-in var(--enter);
  }
  .bar {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2) var(--s-3);
    padding: var(--s-3) var(--s-4);
    border-bottom: 1px solid var(--line);
  }
  .grow {
    flex: 1;
  }
  .kinds {
    flex: none;
    display: flex;
    gap: 2px;
    padding: 3px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .kinds button {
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
    white-space: nowrap;
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .kinds button:hover:not(:disabled) {
    color: var(--n-8);
  }
  .kinds button[aria-selected='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .kinds button:disabled {
    opacity: 0.4;
  }
  .count {
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
    color: var(--n-6);
    font-variant-numeric: tabular-nums;
  }
  .filter {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    flex: 0 1 280px;
    min-width: 180px;
    height: var(--control);
    padding: 0 var(--s-1) 0 var(--s-3);
    transition: border-color var(--fast);
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .filter:focus-within {
    border-color: var(--line-focus);
  }
  .filter input {
    flex: 1;
    min-width: 0;
    background: none;
    border: 0;
    outline: none;
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  .filter input::placeholder {
    color: var(--n-6);
  }
  .filter .icon-btn {
    width: 24px;
    height: 24px;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--s-4);
  }
  .state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-7) var(--s-4);
    color: var(--n-6);
    text-align: center;
  }
  .state p {
    margin: 0;
  }
  .more {
    max-height: 220px;
    margin-top: var(--s-3);
    overflow: hidden;
  }

  /* Fotos y vídeos */
  .feed {
    display: flex;
    align-items: flex-start;
    gap: var(--s-3);
  }
  .col {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  .tile {
    position: relative;
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--n-3);
  }
  .shot {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    padding: 0;
    display: block;
    border-radius: inherit;
  }
  .shot img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    transition: transform var(--enter-slow);
  }
  .tile:hover .shot img {
    transform: scale(1.03);
  }
  .blank {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--n-6);
  }
  .veil {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    background: var(--veil);
    color: var(--n-8);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .badge {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: var(--veil);
    color: var(--n-8);
  }
  .badge.center {
    position: absolute;
    inset: 0;
    margin: auto;
  }
  .meta {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    display: flex;
    align-items: flex-end;
    gap: var(--s-2);
    padding: var(--s-5) var(--s-2) var(--s-2) var(--s-3);
    background: linear-gradient(transparent, var(--veil-strong));
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--fast);
  }
  .tile:hover .meta,
  .tile:focus-within .meta {
    opacity: 1;
  }
  .meta .icon-btn {
    pointer-events: auto;
    flex: none;
    color: var(--n-8);
  }
  .who {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.3;
  }
  .author {
    color: var(--n-8);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .date {
    color: var(--n-7);
    font-size: var(--t-2xs);
    white-space: nowrap;
  }

  /* Archivos */
  .files {
    list-style: none;
    margin: 0 auto;
    padding: 0;
    max-width: 760px;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .file {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .name {
    color: var(--n-8);
    font-weight: var(--w-medium);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub {
    color: var(--n-6);
    font-size: var(--t-xs);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .caption {
    margin-top: 2px;
    color: var(--n-7);
    font-size: var(--t-xs);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .shot-small {
    flex: none;
    width: 96px;
    height: 64px;
    object-fit: cover;
    border-radius: var(--r-sm);
    background: var(--n-3);
  }
  .about {
    color: var(--n-7);
    font-size: var(--t-xs);
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .file.link .sub {
    margin-top: 2px;
  }
  .file .btn {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    height: 32px;
    padding: 0 var(--s-3);
    font-size: var(--t-xs);
  }
  @media (max-width: 720px) {
    .file {
      flex-wrap: wrap;
    }
    .info {
      flex-basis: calc(100% - 52px);
    }
  }
</style>
