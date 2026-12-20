<script lang="ts">
  // El cuadrito de un archivo: dentro va su extensión real (`.pdf`, `.exe`),
  // que es lo que dice qué es. Sin extensión, el icono de archivo.
  import { isProgram, splitName } from '../lib/files.svelte';
  import Icon from './Icon.svelte';

  let { name, busy = false }: { name: string; busy?: boolean } = $props();

  const ext = $derived(splitName(name).ext.toLowerCase());
  /** Las muy largas se cortan: la entera se lee en el nombre. */
  const shown = $derived(ext.length > 8 ? `${ext.slice(0, 7)}…` : ext);
</script>

<span class="glyph" class:program={isProgram(name)} class:long={ext.length > 4} aria-hidden="true">
  {#if busy}
    <span class="spinner"></span>
  {:else if ext}
    <span class="ext">.{shown}</span>
  {:else}
    <Icon name="file" size={20} />
  {/if}
</span>

<style>
  .glyph {
    flex: none;
    display: grid;
    place-items: center;
    min-width: 40px;
    height: 40px;
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    border: 1px solid var(--line);
    background: var(--n-3);
    color: var(--n-7);
  }
  .ext {
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.01em;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .long .ext {
    font-size: var(--t-2xs);
  }
  .program {
    color: var(--warning);
  }
</style>
