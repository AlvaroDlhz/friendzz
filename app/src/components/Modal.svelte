<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { tick, type Snippet } from 'svelte';
  import { leaves } from '../lib/motion';
  import Icon from './Icon.svelte';
  import Self from './Modal.svelte';

  let {
    title,
    onclose,
    onback,
    wide = false,
    unsaved = false,
    firm = false,
    children,
  }: {
    title: string;
    onclose: () => void;
    /** Hay un paso anterior dentro de la misma ventana. */
    onback?: () => void;
    /** Para ventanas con secciones: más ancha. */
    wide?: boolean;
    /** Hay algo escrito que se perdería: se pregunta antes de cerrar. */
    unsaved?: boolean;
    /** Va encima de otra: Escape cierra solo esta. */
    firm?: boolean;
    /** Recibe cómo cerrarla, para que el foco vuelva a donde estaba. */
    children: Snippet<[() => void]>;
  } = $props();

  let dialog = $state<HTMLDialogElement>();

  $effect(() => {
    dialog?.showModal();
  });

  // Se avisa en el momento: el evento `close` del navegador llega un poco
  // después y dejaría un hueco antes de la animación de salida.
  let closed = false;
  let asking = $state(false);
  function close() {
    if (closed) return;
    if (unsaved) asking = true;
    else discard();
  }

  /**
   * El navegador puede cerrarla sin preguntar, y con ella la de encima. Si
   * hay algo escrito, se vuelve a abrir y la pregunta se pone delante.
   */
  async function closedByBrowser() {
    if (closed) return;
    if (!unsaved) return discard();
    asking = false;
    dialog?.showModal();
    await tick();
    asking = true;
  }

  /** Atendido aquí, Escape no llega al navegador. */
  function keys(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing || !(unsaved || firm)) return;
    e.preventDefault();
    e.stopPropagation();
    if (!e.repeat) close();
  }

  function discard() {
    if (closed) return;
    closed = true;
    dialog?.close();
    onclose();
  }
</script>

<svelte:window
  onbeforeunload={(e) => {
    if (unsaved) e.preventDefault();
  }}
/>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class:wide
  bind:this={dialog}
  use:leaves={{ veil: true }}
  onclose={closedByBrowser}
  onkeydown={keys}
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
      {#if onback}
        <button class="icon-btn" onclick={onback} aria-label={t('Volver')}>
          <Icon name="chevronLeft" size={22} />
        </button>
      {/if}
      <h2>{title}</h2>
      <button class="icon-btn" onclick={close} aria-label={t('Cerrar')}>
        <Icon name="x" />
      </button>
    </header>
    {@render children(close)}
  </div>
</dialog>

{#if asking}
  <Self firm title={t('¿Cerrar sin guardar?')} onclose={() => (asking = false)}>
    {#snippet children(back)}
      <p class="ask">{t('Se perderá lo que has escrito.')}</p>
      <div class="answers">
        <button class="btn quiet" onclick={discard}>{t('Descartar')}</button>
        <!-- svelte-ignore a11y_autofocus -->
        <button class="btn primary" onclick={back} autofocus>{t('Seguir escribiendo')}</button>
      </div>
    {/snippet}
  </Self>
{/if}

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
  .ask {
    margin: 0;
  }
  .answers {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  h2 {
    font-size: var(--t-lg);
  }
</style>
