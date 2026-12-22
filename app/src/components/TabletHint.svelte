<script lang="ts">
  // El nombre de un botón sin texto, al mantenerlo pulsado en tableta. Va en la
  // capa de arriba del navegador, para verse también sobre un cuadro abierto.
  import { tablet } from '../lib/tablet.svelte';

  const hint = $derived(tablet.hint);

  function place(node: HTMLElement, at: { x: number; y: number }) {
    const put = ({ x, y }: { x: number; y: number }) => {
      if (node.showPopover) node.showPopover();
      // iPadOS 16 no tiene esa capa: dentro del cuadro abierto también se ve.
      else document.querySelector('dialog[open]')?.append(node);
      const { width, height } = node.getBoundingClientRect();
      // Encima del dedo, que si no lo tapa.
      node.style.left = `${Math.max(8, Math.min(x - width / 2, innerWidth - width - 8))}px`;
      node.style.top = `${y - height - 36 > 8 ? y - height - 36 : y + 36}px`;
    };
    put(at);
    return { update: put };
  }
</script>

{#if hint}
  {#key hint}
    <div class="name" popover="manual" role="status" use:place={hint}>{hint.text}</div>
  {/key}
{/if}

<style>
  .name {
    position: fixed;
    z-index: 100;
    inset: auto;
    max-width: 320px;
    margin: 0;
    padding: var(--s-2) var(--s-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--n-4);
    color: var(--n-8);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    overflow-wrap: anywhere;
    box-shadow: var(--shadow-pop);
    pointer-events: none;
  }
</style>
