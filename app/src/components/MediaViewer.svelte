<script lang="ts">
  // Visor a pantalla completa de una imagen o un vídeo ya descargado.
  import { onMount } from 'svelte';
  import type { FileInfo } from '../lib/api';
  import { formatSize, readBlob, save } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  let { file, onclose }: { file: FileInfo; onclose: () => void } = $props();

  let dialog = $state<HTMLDialogElement>();
  let url = $state<string | null>(null);
  let error = $state('');
  let saving = $state(false);

  onMount(() => {
    dialog?.showModal();
    let alive = true;
    let made: string | null = null;
    readBlob(file).then(
      (blob) => {
        if (!alive) return;
        made = URL.createObjectURL(blob);
        url = made;
      },
      (e) => (error = errorText(e)),
    );
    return () => {
      alive = false;
      if (made) URL.revokeObjectURL(made);
    };
  });

  async function saveAs() {
    if (saving) return;
    saving = true;
    try {
      if (await save(file)) app.notify('Archivo guardado');
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      saving = false;
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={dialog}
  {onclose}
  onclick={(e) => {
    if ((e.target as HTMLElement).closest('.stage > *, header') === null) dialog?.close();
  }}
>
  <header>
    <span class="name">{file.name}</span>
    <span class="size">{formatSize(file.size)}</span>
    <button class="btn quiet" onclick={saveAs} disabled={saving}>
      <Icon name="download" size={16} />
      {saving ? 'Guardando…' : 'Guardar como…'}
    </button>
    <button class="icon-btn" onclick={() => dialog?.close()} title="Cerrar (Esc)" aria-label="Cerrar">
      <Icon name="x" />
    </button>
  </header>
  <div class="stage">
    {#if error}
      <p class="error">No se pudo abrir: {error}</p>
    {:else if !url}
      <span class="spinner"></span>
    {:else if file.kind === 'video'}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        src={url}
        controls
        autoplay
        onerror={() => (error = 'este equipo no puede reproducir ese formato. Guárdalo para verlo con otro programa.')}
      ></video>
    {:else}
      <img src={url} alt={file.name} />
    {/if}
  </div>
</dialog>

<style>
  dialog {
    width: 100vw;
    height: 100vh;
    max-width: none;
    max-height: none;
    margin: 0;
    padding: 0;
    border: 0;
    background: rgb(13 16 18 / 0.94);
    color: var(--n-8);
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  dialog::backdrop {
    background: transparent;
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
    font-weight: 500;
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
    flex: 1;
    min-height: 0;
    display: grid;
    place-items: center;
    padding: 0 var(--s-5) var(--s-5);
  }
  img,
  video {
    max-width: 100%;
    max-height: 100%;
    min-height: 0;
    object-fit: contain;
    border-radius: var(--r-sm);
  }
  .stage > :global(*) {
    grid-area: 1 / 1;
  }
  .error {
    max-width: 420px;
    text-align: center;
    font-size: var(--t-sm);
  }
</style>
