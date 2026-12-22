<script lang="ts">
  import { swipes } from '../lib/tablet.svelte';
  import { t } from '../lib/i18n.svelte';
  // Visor de una imagen o un vídeo ya descargado, con paso a los demás del
  // chat. Ocupa la ventana menos su barra, que sigue sirviendo para moverla.
  import { onMount, untrack } from 'svelte';
  import { fileUrl, inTauri, type FileInfo } from '../lib/api';
  import { formatSize, readBlob, save } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  let {
    file,
    files = [],
    onchange,
    onclose,
  }: {
    file: FileInfo;
    /** Los que se pueden ver en este chat, del más antiguo al más nuevo. */
    files?: FileInfo[];
    onchange?: (file: FileInfo) => void;
    onclose: () => void;
  } = $props();

  let root = $state<HTMLDivElement>();
  let strip = $state<HTMLDivElement>();
  let url = $state<string | null>(null);
  let error = $state('');
  /** La imagen o el vídeo ya tiene algo que enseñar. */
  let loaded = $state(false);
  /** Segundo intento pendiente, leyendo el archivo entero. */
  let retry: (() => void) | null = null;
  let saving = $state(false);

  const hollow = $derived(
    `data:image/svg+xml,${encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="${file.width || 640}" height="${file.height || 400}"/>`,
    )}`,
  );

  const index = $derived(files.findIndex((f) => f.id === file.id));
  const prev = $derived(index > 0 ? files[index - 1] : null);
  const next = $derived(index >= 0 && index < files.length - 1 ? files[index + 1] : null);

  // La vista web pide el archivo al nodo por su dirección y lo recibe por
  // tramos: un vídeo largo no pasa entero por la memoria.
  $effect(() => {
    const current = file;
    let alive = true;
    let made: string | null = null;
    // Sin seguirla: si llega con el visor abierto, no se empieza de nuevo.
    const address = untrack(() => fileUrl(current.id));
    url = address ?? null;
    error = '';
    loaded = false;
    // Si la vista web no sabe cargarlo así, se lee entero como antes.
    retry = () => {
      retry = null;
      url = null;
      readBlob(current).then(
        (blob) => {
          if (!alive) return;
          made = URL.createObjectURL(blob);
          url = made;
        },
        (e) => {
          if (alive) error = errorText(e);
        },
      );
    };
    if (!address) retry();
    return () => {
      alive = false;
      retry = null;
      if (made) URL.revokeObjectURL(made);
    };
  });

  function onMediaError() {
    if (retry) retry();
    else if (file.kind === 'video') {
      error = t('este equipo no puede reproducir ese formato. Guárdalo para verlo con otro programa.');
    } else {
      error = t('el archivo no se pudo leer.');
    }
  }

  // La miniatura de lo que se ve queda siempre a la vista, centrada.
  $effect(() => {
    void file.id;
    strip
      ?.querySelector('.thumb.current')
      ?.scrollIntoView({ inline: 'center', block: 'nearest', behavior: 'smooth' });
  });

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    root?.focus();
    return () => before?.focus?.();
  });

  function go(to: FileInfo | null) {
    if (to) onchange?.(to);
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      onclose();
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      // En un vídeo las flechas son suyas: adelantan y atrasan.
      if ((e.target as HTMLElement).tagName === 'VIDEO') return;
      go(e.key === 'ArrowLeft' ? prev : next);
    } else if (e.key === 'Tab' && root) {
      // El foco no sale del visor mientras está abierto.
      const stops = [...root.querySelectorAll<HTMLElement>('button:not(:disabled), video')];
      if (!stops.length) return;
      const at = stops.indexOf(document.activeElement as HTMLElement);
      const to = e.shiftKey ? (at <= 0 ? stops.length - 1 : at - 1) : (at + 1) % stops.length;
      stops[to].focus();
    } else {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  async function saveAs() {
    if (saving) return;
    saving = true;
    try {
      if (await save(file)) app.notify(t('Archivo guardado'));
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      saving = false;
    }
  }
</script>

<svelte:window onkeydowncapture={onKey} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  class="viewer"
  class:below={inTauri}
  role="dialog"
  aria-modal="true"
  aria-label={file.name}
  tabindex="-1"
  bind:this={root}
  onclick={(e) => {
    if ((e.target as HTMLElement).closest('.media, header, .nav, .thumb') === null) onclose();
  }}
>
  <header>
    <span class="name">{file.name}</span>
    <span class="size">
      {formatSize(file.size)}{files.length > 1 && index >= 0
        ? ` · ${t('{n} de {total}', { n: index + 1, total: files.length })}`
        : ''}
    </span>
    <button class="btn quiet" onclick={saveAs} disabled={saving}>
      <Icon name="download" size={16} />
      {saving ? t('Guardando…') : t('Guardar como…')}
    </button>
    <button class="icon-btn" onclick={onclose} title={t('Cerrar (Esc)')} aria-label={t('Cerrar')}>
      <Icon name="x" />
    </button>
  </header>
  <div class="stage" use:swipes={{ left: () => go(next), right: () => go(prev) }}>
    {#if error}
      <p class="error media">{t('No se pudo abrir: {reason}', { reason: error })}</p>
    {:else}
      {#if !loaded}
        <!-- Una imagen hueca con las medidas de la que viene: encaja igual. -->
        <img class="media hollow" src={hollow} alt={t('Cargando…')} />
      {/if}
      {#if url && file.kind === 'video'}
        {#key url}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video
            class="media"
            class:pending={!loaded}
            src={url}
            controls
            autoplay
            onloadeddata={() => (loaded = true)}
            onerror={onMediaError}
          ></video>
        {/key}
      {:else if url}
        {#key url}
          <img
            class="media"
            class:pending={!loaded}
            src={url}
            alt={file.name}
            onload={() => (loaded = true)}
            onerror={onMediaError}
          />
        {/key}
      {/if}
    {/if}
    {#if files.length > 1}
      <button
        class="nav prev"
        onclick={() => go(prev)}
        disabled={!prev}
        title={t('Anterior (←)')}
        aria-label={t('Anterior')}
      >
        <Icon name="chevronLeft" size={22} />
      </button>
      <button
        class="nav next"
        onclick={() => go(next)}
        disabled={!next}
        title={t('Siguiente (→)')}
        aria-label={t('Siguiente')}
      >
        <Icon name="chevronRight" size={22} />
      </button>
    {/if}
  </div>
  {#if files.length > 1}
    <div class="strip" bind:this={strip}>
      {#each files as f (f.id)}
        <button
          class="thumb"
          class:current={f.id === file.id}
          onclick={() => go(f)}
          title={f.name}
          aria-label={f.name}
          aria-current={f.id === file.id}
        >
          {#if f.thumb}
            <img src={f.thumb} alt="" draggable="false" />
          {/if}
          {#if f.kind === 'video'}
            <span class="play"></span>
          {/if}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .viewer {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: flex;
    flex-direction: column;
    background: var(--veil-strong);
    color: var(--n-8);
    outline: none;
    animation: fade-in var(--enter);
  }
  /* Debajo de la barra de la ventana, que mide 32px. */
  .viewer.below {
    top: 32px;
  }
  header {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: 52px;
    padding: 0 var(--s-4);
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: var(--w-medium);
  }
  .size {
    flex: 1;
    font-size: var(--t-xs);
    color: var(--n-6);
    white-space: nowrap;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: grid;
    place-items: center;
    padding: 0 64px var(--s-3);
  }
  .nav {
    position: absolute;
    top: 50%;
    width: 44px;
    height: 44px;
    display: grid;
    place-items: center;
    margin-top: -28px;
    border-radius: 50%;
    color: var(--n-8);
    background: var(--line);
    transition: background var(--fast);
  }
  .nav:hover:not(:disabled) {
    background: var(--line-strong);
  }
  .nav:disabled {
    opacity: 0.25;
  }
  .nav.prev {
    left: var(--s-3);
  }
  .nav.next {
    right: var(--s-3);
  }
  img,
  video {
    max-width: 100%;
    max-height: 100%;
    min-height: 0;
    object-fit: contain;
    border-radius: var(--r-sm);
  }
  /* La silueta de lo que carga, como en `Skeleton.svelte`; solo si tarda. */
  .hollow {
    background: var(--grain) var(--grain-3);
    background-size: 128px 128px;
    image-rendering: pixelated;
    animation: fade-in var(--enter) 150ms backwards;
  }
  .stage > :global(:not(.nav)) {
    grid-area: 1 / 1;
  }
  .strip {
    flex: none;
    display: flex;
    gap: var(--s-2);
    padding: var(--s-2) var(--s-4) var(--s-4);
    overflow-x: auto;
    scrollbar-width: none;
  }
  /* Con márgenes automáticos se centra si cabe y se desplaza si no. */
  .thumb:first-child {
    margin-left: auto;
  }
  .thumb:last-child {
    margin-right: auto;
  }
  .thumb {
    position: relative;
    flex: none;
    width: 56px;
    height: 56px;
    padding: 0;
    overflow: hidden;
    border-radius: var(--r-sm);
    background: var(--line);
    opacity: 0.45;
    outline: 2px solid transparent;
    outline-offset: -2px;
    transition:
      opacity var(--fast),
      outline-color var(--fast);
  }
  .thumb:hover {
    opacity: 0.8;
  }
  .thumb.current {
    opacity: 1;
    outline-color: var(--n-8);
  }
  .thumb img {
    width: 100%;
    height: 100%;
    max-width: none;
    max-height: none;
    object-fit: cover;
    border-radius: 0;
  }
  .play {
    position: absolute;
    inset: 0;
    margin: auto;
    width: 0;
    height: 0;
    border-style: solid;
    border-width: 7px 0 7px 12px;
    border-color: transparent transparent transparent var(--n-8);
    filter: drop-shadow(0 0 3px var(--n-0));
  }
  .pending {
    opacity: 0;
  }
  .error {
    max-width: 420px;
    text-align: center;
    font-size: var(--t-sm);
  }
</style>
