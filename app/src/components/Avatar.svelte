<script lang="ts">
  import { avatarColor, initial, statusLabel } from '../lib/format';
  import { app } from '../lib/state.svelte';

  let {
    id,
    name,
    size = 32,
    status,
    image,
  }: {
    id: string;
    name: string;
    size?: number;
    /** Con estado se dibuja el punto en la esquina. */
    status?: string;
    /** Huella de la imagen. Si se omite, se usa la foto del usuario `id`. */
    image?: string | null;
  } = $props();

  const hash = $derived(image === undefined ? app.avatars[id] : image);
  const src = $derived(hash ? app.images[hash] : undefined);
</script>

<span class="avatar" style:width="{size}px" style:height="{size}px">
  {#if src}
    <img class="face" {src} alt="" draggable="false" style:border-radius="{Math.round(size * 0.28)}px" />
  {:else}
    <span
      class="face"
      style:background={avatarColor(id)}
      style:font-size="{Math.round(size * 0.42)}px"
      style:border-radius="{Math.round(size * 0.28)}px"
    >
      {initial(name)}
    </span>
  {/if}
  {#if status !== undefined}
    <span class="dot status-dot {status}" title={statusLabel(status)}></span>
  {/if}
</span>

<style>
  .avatar {
    position: relative;
    flex: none;
    display: inline-block;
  }
  .face {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    color: var(--on-primary);
    font-weight: var(--w-strong);
    line-height: 1;
    user-select: none;
  }
  img.face {
    display: block;
    object-fit: cover;
  }
  .dot {
    position: absolute;
    right: -3px;
    bottom: -3px;
    width: 12px;
    height: 12px;
    border: 2px solid var(--n-1);
  }
</style>
