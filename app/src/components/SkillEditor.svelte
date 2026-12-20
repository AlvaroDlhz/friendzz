<script lang="ts">
  // Donde se escribe una skill: Markdown en texto plano, que se guarda
  // exactamente como se ve. La vista previa va al lado, o en otra pestaña si
  // no hay sitio para las dos.
  import { onMount, type Snippet } from 'svelte';
  import { fit } from '../lib/fit';
  import { i18n, t } from '../lib/i18n.svelte';
  import { size } from '../lib/skill';

  let {
    value,
    onchange,
    limit,
    start,
    end,
    notice,
    preview,
  }: {
    value: string;
    onchange: (text: string) => void;
    /** Cuántos caracteres caben. */
    limit: number;
    /** A los lados de la cabecera: salir y publicar. */
    start: Snippet;
    end: Snippet;
    /** Un aviso bajo la cabecera, si lo hay. */
    notice?: Snippet;
    preview: Snippet;
  } = $props();

  let width = $state(0);
  const split = $derived(width >= 860);
  let tab = $state<'write' | 'preview'>('write');
  let area = $state<HTMLTextAreaElement>();

  const used = $derived(size(value));
  const number = (n: number) => new Intl.NumberFormat(i18n.locale).format(n);

  onMount(() => {
    if (!area) return;
    // En una nueva, el cursor donde va el nombre, que es lo primero.
    const name = /^---\nname: ?(?=\n)/.exec(value);
    const at = name ? name[0].length : 0;
    area.focus();
    area.setSelectionRange(at, at);
    area.scrollTop = 0;
  });

  /** Tras Escape, Tab vuelve a mover el foco, como en el resto de la página. */
  let leaving = $state(false);

  /** Escribe como si se tecleara: así Ctrl+Z también lo deshace. */
  function insert(text: string) {
    if (text) document.execCommand('insertText', false, text);
    else document.execCommand('delete');
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      leaving = true;
      return;
    }
    if (e.key !== 'Tab') {
      if (!['Shift', 'Control', 'Alt', 'Meta'].includes(e.key)) leaving = false;
      return;
    }
    if (leaving || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    const box = e.currentTarget as HTMLTextAreaElement;
    const { selectionStart: from, selectionEnd: to } = box;
    const first = box.value.lastIndexOf('\n', from - 1) + 1;
    if (!e.shiftKey && from === to) return insert('  ');
    // Con varias líneas elegidas, o para quitar sangría: líneas enteras.
    const last = box.value.indexOf('\n', Math.max(from, to - 1));
    const stop = last < 0 ? box.value.length : last;
    const old = box.value.slice(first, stop);
    const next = e.shiftKey ? old.replace(/^(?: {1,2}|\t)/gm, '') : old.replace(/^(?=.)/gm, '  ');
    if (next === old) return;
    box.setSelectionRange(first, stop);
    insert(next);
    if (from === to) {
      const at = Math.max(first, from - (old.length - next.length));
      box.setSelectionRange(at, at);
    } else box.setSelectionRange(first, first + next.length);
  }
</script>

<div class="skill" bind:clientWidth={width}>
  <div class="head" use:fit={1}>
    {@render start()}
    {#if !split}
      <div class="views" role="tablist" aria-label={t('Vista')}>
        <button type="button" role="tab" aria-selected={tab === 'write'} onclick={() => (tab = 'write')}>
          {t('Escribir')}
        </button>
        <button type="button" role="tab" aria-selected={tab === 'preview'} onclick={() => (tab = 'preview')}>
          {t('Vista previa')}
        </button>
      </div>
    {/if}
    <div class="end">{@render end()}</div>
  </div>
  {@render notice?.()}

  <div class="panes" class:split>
    <!-- Se oculta en vez de quitarse: no se pierden el cursor ni el deshacer. -->
    <textarea
      bind:this={area}
      hidden={!split && tab !== 'write'}
      {value}
      oninput={(e) => onchange(e.currentTarget.value)}
      onkeydown={onKey}
      onblur={() => (leaving = false)}
      aria-label={t('Texto de la skill, en Markdown')}
      aria-describedby="skill-keys"
      spellcheck="false"
      autocapitalize="off"
      autocomplete="off"
    ></textarea>
    {#if split || tab === 'preview'}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <div class="preview" role="region" aria-label={t('Vista previa')} tabindex="0">
        {@render preview()}
      </div>
    {/if}
  </div>

  <div class="foot">
    <span id="skill-keys" class:live={leaving}>
      {leaving ? t('Ahora Tab sale del texto') : t('Tab sangra. Para salir con el teclado, Escape y luego Tab')}
    </span>
    <span class="count" class:warn={used > limit * 0.9} class:over={used > limit}>
      {t('{n} de {total} caracteres', { n: number(used), total: number(limit) })}
    </span>
  </div>
</div>

<style>
  .skill {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--canvas);
  }
  .head {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: 36px;
    padding: 0 var(--s-1) 0 var(--s-3);
    border-bottom: 1px solid var(--line);
    background: var(--panel);
    white-space: nowrap;
  }
  .head > :global(*) {
    flex: none;
  }
  .head:global([data-tight='1'] .back-text) {
    display: none;
  }
  .end {
    margin-left: auto;
    display: flex;
  }
  .views {
    display: flex;
    gap: 2px;
  }
  .views button {
    height: 28px;
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .views button:hover {
    color: var(--n-8);
  }
  .views button[aria-selected='true'] {
    background: var(--n-3);
    color: var(--n-8);
  }
  .panes {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .panes.split {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  }
  textarea {
    min-height: 0;
    padding: var(--s-4) var(--s-5);
    border: 0;
    outline: none;
    resize: none;
    background: transparent;
    color: var(--n-8);
    font-family: var(--mono);
    font-size: var(--t-sm);
    line-height: 1.6;
    tab-size: 2;
    overflow: auto;
    overflow-wrap: anywhere;
  }
  textarea[hidden] {
    display: none;
  }
  textarea:focus-visible {
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }
  .preview {
    min-height: 0;
    padding: var(--s-4) var(--s-5);
    overflow: auto;
    background: var(--panel);
  }
  .preview:focus-visible {
    outline-offset: -2px;
  }
  .split .preview {
    border-left: 1px solid var(--line);
  }
  .foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-4);
    min-height: 28px;
    padding: 0 var(--s-3);
    border-top: 1px solid var(--line);
    background: var(--panel);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .live {
    color: var(--n-8);
  }
  .count {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .warn {
    color: var(--warning);
  }
  .over {
    color: var(--danger);
  }
</style>
