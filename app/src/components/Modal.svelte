<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import type { Snippet } from 'svelte';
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
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class:wide
  bind:this={dialog}
  onclose={onclose}
  onclick={(e) => {
    if (e.target === dialog) dialog?.close();
  }}
>
  <div class="panel">
    <header>
      <h2>{title}</h2>
      <button class="icon-btn" onclick={() => dialog?.close()} aria-label={t('Cerrar')}>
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
    border: 1px solid var(--n-4);
    border-radius: var(--r-md);
    background: var(--n-2);
    color: inherit;
    box-shadow: var(--shadow-pop);
  }
  dialog.wide {
    width: min(720px, calc(100vw - 32px));
  }
  dialog::backdrop {
    background: rgba(5, 7, 8, 0.7);
  }
  dialog[open] {
    animation: pop 160ms ease-out;
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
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
