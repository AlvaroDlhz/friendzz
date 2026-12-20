<script lang="ts">
  import type { Snippet } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  import { message as errorText } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import ImageCropper from './ImageCropper.svelte';

  let {
    label,
    id,
    name,
    image,
    save,
    card,
  }: {
    label?: string;
    /** Para el color y la inicial cuando no hay imagen. */
    id: string;
    name: string;
    /** Huella de la imagen actual. */
    image: string | null;
    /** Guarda la imagen nueva (JPEG en base64) o la quita con `null`. */
    save: (data: string | null) => Promise<void>;
    /**
     * Otra forma de enseñar la imagen actual, en lugar de la foto con sus
     * botones. También admite soltarle una imagen encima (`over`).
     */
    card?: Snippet<[{ pick: () => void; remove: () => void; busy: boolean; over: boolean }]>;
  } = $props();

  const MAX_FILE = 20 * 1024 * 1024;

  let input = $state<HTMLInputElement>();
  let source = $state<string | null>(null);
  let busy = $state(false);
  let error = $state('');

  function choose(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    // Permite volver a elegir el mismo archivo.
    if (input) input.value = '';
    if (file) take(file);
  }

  /** Hay un archivo arrastrado encima. */
  let over = $state(false);

  function onDrag(e: DragEvent) {
    if (!card || source || busy || !e.dataTransfer?.types.includes('Files')) return;
    e.preventDefault();
    over = true;
  }

  function onDrop(e: DragEvent) {
    if (!over) return;
    e.preventDefault();
    over = false;
    const file = e.dataTransfer?.files[0];
    if (file) take(file);
  }

  function take(file: File) {
    error = '';
    if (!['image/png', 'image/jpeg', 'image/webp'].includes(file.type)) {
      error = t('Elige una imagen PNG, JPG o WebP.');
      return;
    }
    if (file.size > MAX_FILE) {
      error = t('Esa imagen pesa más de 20 MB. Elige una más pequeña.');
      return;
    }
    // Como `data:` URL y no `blob:`, que la política de contenido no admite.
    const reader = new FileReader();
    reader.onload = () => (source = reader.result as string);
    reader.onerror = () => (error = t('No se pudo leer el archivo.'));
    reader.readAsDataURL(file);
  }

  async function apply(data: string | null) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await save(data);
      source = null;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="field"
  ondragover={onDrag}
  ondragleave={(e) => {
    if (!(e.currentTarget as Node).contains(e.relatedTarget as Node | null)) over = false;
  }}
  ondrop={onDrop}
>
  {#if label}<span class="label">{label}</span>{/if}
  {#if source}
    <ImageCropper
      src={source}
      {busy}
      oncancel={() => (source = null)}
      onconfirm={apply}
      onerror={() => {
        source = null;
        error = t('No se pudo abrir esa imagen. Prueba con otra.');
      }}
    />
  {:else if card}
    {@render card({ pick: () => input?.click(), remove: () => apply(null), busy, over })}
  {:else}
    <div class="current">
      <Avatar {id} {name} size={72} {image} />
      <div class="actions">
        <button class="btn quiet" type="button" onclick={() => input?.click()} disabled={busy}>
          {image ? t('Cambiar imagen') : t('Subir imagen')}
        </button>
        {#if image}
          <button class="btn quiet remove" type="button" onclick={() => apply(null)} disabled={busy}>
            {t('Quitar')}
          </button>
        {/if}
      </div>
    </div>
    <p class="hint">{t('PNG, JPG o WebP. Podrás recortarla antes de guardarla.')}</p>
  {/if}
  {#if error}<p class="error">{error}</p>{/if}
  <input
    bind:this={input}
    type="file"
    accept="image/png,image/jpeg,image/webp"
    onchange={choose}
    hidden
  />
</div>

<style>
  .current {
    display: flex;
    align-items: center;
    gap: var(--s-4);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }
  .remove:hover:not(:disabled) {
    color: var(--danger);
  }
</style>
