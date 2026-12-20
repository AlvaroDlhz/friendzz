<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import type { Snippet } from 'svelte';
  import { leaves } from '../lib/motion';
  import Icon from './Icon.svelte';

  let {
    title,
    onclose,
    wide = false,
    children,
  }: {
    title: string;
    onclose: () => void;
    /** Para ventanas con secciones: más ancha. */
    wide?: boolean;
    children: Snippet;
  } = $props();

  let dialog = $state<HTMLDialogElement>();

  $effect(() => {
    dialog?.showModal();
  });

  // Se avisa en el momento: el evento `close` del navegador llega un poco
  // después y dejaría un hueco antes de la animación de salida.
  let closed = false;
  function close() {
    if (closed) return;
    closed = true;
    dialog?.close();
    onclose();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class:wide
  bind:this={dialog}
  use:leaves={{ veil: true }}
  onclose={close}
  oncancel={(e) => {
    // El de un selector de archivos también sube hasta aquí.
    if (e.target !== dialog) return;
    e.preventDefault();
    close();
  }}
  onclick={(e) => {
    if (e.target === dialog) close();
  }}
>
  <div class="panel">
    <header>
      <h2>{title}</h2>
      <button class="icon-btn" onclick={close} aria-label={t('Cerrar')}>
        <Icon name="x" />
      </button>
    </header>
    {@render children()}
  </div>
</dialog>

<style>
  dialog {
    width: min(440px, calc(100vw - 32px));
    padding: 0;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-xl);
    background: var(--raised);
    color: inherit;
    box-shadow: var(--shadow-pop);
  }
  dialog.wide {
    width: min(720px, calc(100vw - 32px));
  }
  dialog::backdrop {
    background: var(--scrim);
    backdrop-filter: blur(6px);
  }
  dialog[open] {
    animation: pop-in var(--enter);
  }
  dialog[open]::backdrop {
    animation: fade-in var(--enter);
  }
  .panel {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    padding: var(--s-5);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: calc(var(--s-1) * -1) calc(var(--s-2) * -1) 0 0;
  }
  h2 {
    font-size: var(--t-lg);
  }
</style>
