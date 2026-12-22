<script lang="ts">
  import type { Snippet } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  // Archivo adjunto dentro de un mensaje: imagen, vídeo, audio o tarjeta de archivo.
  import { fileUrl, type FileInfo } from '../lib/api';
  import { download, formatSize, isAudio, isProgram, save, splitName, transfers } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import { shape } from '../lib/album';
  import AudioPlayer from './AudioPlayer.svelte';
  import FileGlyph from './FileGlyph.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';

  let {
    file,
    onview,
    tiled = false,
    quiet = tiled,
    stamp,
  }: {
    file: FileInfo;
    onview: (file: FileInfo) => void;
    /** Junto a otras fotos: ocupa el hueco que le den. */
    tiled?: boolean;
    /** Sin sitio para avisos debajo: van en el rótulo. */
    quiet?: boolean;
    /** La hora, si no hay texto: el reproductor de audio la lleva en su última fila. */
    stamp?: Snippet;
  } = $props();

  let saving = $state(false);

  const transfer = $derived(transfers[file.id]);
  const ready = $derived(file.ready || transfer?.state === 'ready');
  const downloading = $derived(!ready && transfer?.state === 'downloading');
  const failed = $derived(!ready && transfer?.state === 'failed');
  const percent = $derived(
    transfer && transfer.size > 0 ? Math.round((transfer.done / transfer.size) * 100) : 0,
  );
  /**
   * Las imágenes pequeñas de quien se aceptan llegan solas; mientras, solo
   * se espera. Las de los demás, cuando se piden.
   */
  const arriving = $derived(
    !ready &&
      !downloading &&
      !failed &&
      file.trusted &&
      file.kind === 'image' &&
      file.size <= 10 * 1024 * 1024,
  );
  const parts = $derived(splitName(file.name));
  const program = $derived(isProgram(file.name));
  const media = $derived(file.kind !== 'file');
  /** El audio que este navegador no pudo reproducir: se queda en archivo. */
  let mute = $state<string | null>(null);
  const audio = $derived(!media && isAudio(file) && mute !== file.id);
  /** Con las medidas de verdad se reserva el alto antes de cargar nada. */
  const form = $derived(shape(file));
  /** La miniatura tiene menos puntos de los que ocupa en esta pantalla. */
  let short = $state(false);
  /**
   * Solo entonces, y si el archivo ya está aquí, se enseña el original. Los
   * GIF siguen quietos hasta abrirlos.
   */
  const sharp = $derived(
    short &&
      ready &&
      file.kind === 'image' &&
      file.mime !== 'image/gif' &&
      file.size <= 10 * 1024 * 1024,
  );
  const url = $derived(fileUrl(file.id));
  /** El archivo cuyo original no se pudo enseñar: se queda la miniatura. */
  let broken = $state<string | null>(null);
  /** Con el original a la vista sobra la miniatura, que asomaría por debajo. */
  let shown = $state<string | null>(null);

  function measure(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    short = img.naturalWidth < img.clientWidth * devicePixelRatio;
  }

  function start() {
    download(file).catch((e) => app.notify(errorText(e), 'error'));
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

  function activate() {
    if (ready) {
      if (media) onview(file);
      else void saveAs();
    } else if (!downloading) {
      start();
    }
  }

  const status = $derived(
    downloading
      ? t('Descargando… {percent} %', { percent })
      : failed
        ? t('No disponible ahora: nadie conectado lo tiene')
        : arriving
          ? t('Llegará cuando haya alguien conectado que la tenga')
          : null,
  );
  const action = $derived(
    ready
      ? file.kind === 'image'
        ? t('Ver imagen {name}', { name: file.name })
        : file.kind === 'video'
          ? t('Reproducir {name}', { name: file.name })
          : t('Guardar {name}', { name: file.name })
      : downloading
        ? t('Descargando {name}', { name: file.name })
        : t('Descargar {name} ({size})', { name: file.name, size: formatSize(file.size) }),
  );
</script>

{#if media}
  <button
    class="media"
    class:tiled
    class:exact={form.exact}
    style:--r={form.ratio}
    onclick={activate}
    disabled={downloading}
    title={quiet && status ? status : action}
    aria-label={quiet && status ? `${action}. ${status}` : action}
  >
    {#if file.thumb && (file.trusted || ready)}
      <img class:under={shown === file.id} src={file.thumb} alt="" draggable="false" onload={measure} />
      {#if sharp && broken !== file.id && url}
        <img
          src={url}
          alt=""
          draggable="false"
          loading="lazy"
          decoding="async"
          onload={() => (shown = file.id)}
          onerror={() => (broken = file.id)}
        />
      {/if}
    {:else if arriving}
      <!-- Llega sola, aunque puede tardar: su silueta y, debajo, de qué depende. -->
      <Skeleton />
    {:else}
      <span class="blank"><Icon name={file.kind} size={28} /></span>
    {/if}
    {#if ready && file.kind === 'video'}
      <span class="badge"><Icon name="play" size={20} /></span>
    {:else if downloading}
      <span class="veil">
        <span class="spinner"></span>
        <span>{percent} %</span>
      </span>
    {:else if !ready && !(arriving && !file.thumb)}
      <span class="veil">
        {#if arriving}
          <span class="spinner"></span>
        {:else}
          <span class="badge"><Icon name="download" size={20} /></span>
          <span>{failed ? t('Reintentar') : formatSize(file.size)}</span>
        {/if}
      </span>
    {/if}
  </button>
  {#if !quiet && (failed || (arriving && !file.thumb))}
    <span class="note">{status}</span>
  {/if}
{:else if audio}
  {#key file.id}
    <AudioPlayer
      {file}
      {ready}
      {downloading}
      {failed}
      {status}
      {saving}
      onfetch={start}
      onsave={saveAs}
      onbroken={() => (mute = file.id)}
      {stamp}
    />
  {/key}
{:else}
  <button class="card" class:program onclick={activate} disabled={downloading || saving} title={action}>
    <FileGlyph name={file.name} busy={downloading || saving} />
    <span class="info">
      <span class="name">
        <span class="stem">{parts.stem}</span>{#if parts.ext}<span class="ext">.{parts.ext}</span>{/if}
      </span>
      <span class="sub">
        {#if status}
          {status}
        {:else if saving}
          {t('Guardando…')}
        {:else}
          {#if program}<span class="warn">{t('Programa')}</span>{' · '}{/if}{formatSize(file.size)} · {ready
            ? t('Guardar como…')
            : t('Descargar')}
        {/if}
      </span>
    </span>
  </button>
  {#if downloading}
    <span class="track"><span class="fill" style:width="{percent}%"></span></span>
  {/if}
{/if}

<style>
  .media {
    position: relative;
    flex: none;
    display: block;
    width: 100%;
    /* El alto sale de la proporción real: el hueco es el de la imagen. */
    aspect-ratio: var(--r);
    overflow: hidden;
    container-type: size;
  }
  .media.tiled {
    aspect-ratio: auto;
    height: 100%;
  }
  .media img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  /* El hueco ya tiene su proporción: así no asoma ni medio píxel. */
  .exact img {
    object-fit: fill;
  }
  .media .under {
    visibility: hidden;
  }
  /* El globo recorta lo que sale de él: el marco del foco va por dentro y con
     dos tonos, para verse sobre cualquier foto. */
  .media:focus-visible {
    outline: none;
  }
  .media:focus-visible::after {
    content: '';
    position: absolute;
    inset: 0;
    border: 2px solid var(--n-8);
    border-radius: inherit;
    box-shadow: inset 0 0 0 2px var(--n-0);
  }
  .blank {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    background: var(--n-0);
    color: var(--n-6);
  }
  /* Bajo el velo ya hay otro icono: los dos juntos se pisaban. */
  .blank:has(+ .veil) {
    visibility: hidden;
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
    font-weight: var(--w-medium);
  }
  .badge {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 50%;
    background: var(--veil);
    color: var(--n-8);
    transition:
      background var(--fast),
      color var(--fast);
  }
  /* En una panorámica muy baja los rótulos van en fila. */
  @container (max-height: 90px) {
    .veil {
      flex-direction: row;
    }
    .badge {
      width: 28px;
      height: 28px;
    }
  }
  .media > .badge {
    position: absolute;
    inset: 0;
    margin: auto;
  }
  .media:hover:not(:disabled) .badge {
    background: var(--primary);
    color: var(--on-primary);
  }
  .note {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .card {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    width: 280px;
    max-width: 100%;
    padding: var(--s-2);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--quote);
    text-align: left;
    transition: background var(--fast);
  }
  .card:hover:not(:disabled) {
    background: var(--quote-hover);
  }
  .info {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  /* Si el nombre no cabe se corta por delante: la extensión, que es lo que
     dice qué es el archivo, se ve siempre. */
  .name {
    display: flex;
    min-width: 0;
    font-weight: var(--w-medium);
    color: var(--n-8);
  }
  .stem {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ext {
    flex: none;
    max-width: 60%;
    overflow: hidden;
    white-space: nowrap;
  }
  .program .ext,
  .warn {
    color: var(--warning);
    font-weight: var(--w-strong);
  }
  .sub {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .track {
    display: block;
    height: 3px;
    border-radius: var(--r-full);
    background: var(--line-strong);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width var(--fast);
  }
  .spinner {
    width: 20px;
    height: 20px;
  }
</style>
