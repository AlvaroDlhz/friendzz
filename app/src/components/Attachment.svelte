<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Archivo adjunto dentro de un mensaje: imagen, vídeo o tarjeta de archivo.
  import type { FileInfo } from '../lib/api';
  import { download, formatSize, isProgram, save, splitName, transfers } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import FileGlyph from './FileGlyph.svelte';
  import Icon from './Icon.svelte';

  let { file, onview }: { file: FileInfo; onview: (file: FileInfo) => void } = $props();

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
  const ratio = $derived(
    file.width > 0 && file.height > 0
      ? Math.min(2.4, Math.max(0.56, file.width / file.height))
      : 4 / 3,
  );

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
    style:aspect-ratio={ratio}
    style:width="{Math.round(Math.min(320, 260 * ratio))}px"
    onclick={activate}
    disabled={downloading}
    title={action}
    aria-label={action}
  >
    {#if file.thumb && (file.trusted || ready)}
      <img src={file.thumb} alt="" draggable="false" />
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
    {:else if !ready}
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
  {#if failed || (arriving && !file.thumb)}
    <span class="note">{status}</span>
  {/if}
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
    display: block;
    max-width: 100%;
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--n-0);
  }
  .media:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .media img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .blank {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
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
    background: rgb(13 16 18 / 0.62);
    color: var(--n-8);
    font-size: var(--t-xs);
    font-weight: 500;
  }
  .badge {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 50%;
    background: rgb(13 16 18 / 0.72);
    color: var(--n-8);
  }
  .media > .badge {
    position: absolute;
    inset: 0;
    margin: auto;
  }
  .media:hover:not(:disabled) .badge {
    background: var(--accent);
    color: var(--n-0);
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
    border-radius: var(--r-md);
    background: rgb(13 16 18 / 0.28);
    text-align: left;
    transition: background var(--fast);
  }
  .card:hover:not(:disabled) {
    background: rgb(13 16 18 / 0.45);
  }
  .card:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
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
    font-weight: 500;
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
    font-weight: 600;
  }
  .sub {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .track {
    display: block;
    height: 3px;
    border-radius: 2px;
    background: rgb(13 16 18 / 0.4);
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
