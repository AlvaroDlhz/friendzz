<script lang="ts">
  import { tablet } from '../lib/tablet.svelte';
  import { t } from '../lib/i18n.svelte';
  // Panel flotante para elegir un emoji, un sticker o un GIF. Se abre
  // encima del punto que se le indica y se cierra al pulsar fuera.
  import { onMount, tick, untrack } from 'svelte';
  import { rememberEmoji } from '../lib/emoji';
  import EmojiGrid from './EmojiGrid.svelte';
  import GifGrid from './GifGrid.svelte';
  import { leaves } from '../lib/motion';
  import Icon from './Icon.svelte';
  import StickerGrid from './StickerGrid.svelte';

  type Tab = 'emoji' | 'sticker' | 'gif';
  const TABS = $derived<{ tab: Tab; label: string; search: string }[]>([
    { tab: 'emoji', label: t('Emojis'), search: t('Buscar emojis') },
    { tab: 'sticker', label: t('Stickers'), search: t('Buscar stickers') },
    { tab: 'gif', label: t('GIFs'), search: t('Buscar GIFs') },
  ]);
  const TAB_IDS: Tab[] = ['emoji', 'sticker', 'gif'];
  const LAST_TAB = 'friendzz.picker.tab';

  let {
    x,
    y,
    emojiOnly = false,
    onemoji,
    onsticker,
    ongif,
    onclose,
  }: {
    /** Esquina inferior izquierda del panel, si cabe ahí. */
    x: number;
    y: number;
    /** Solo emojis, sin pestañas: para reaccionar a un mensaje. */
    emojiOnly?: boolean;
    onemoji: (emoji: string) => void;
    onsticker?: (pack: string, sticker: string) => void;
    ongif?: (id: string) => void;
    onclose: () => void;
  } = $props();

  let panel = $state<HTMLElement>();
  let search = $state<HTMLInputElement>();
  let left = $state(0);
  let top = $state(0);
  let placed = $state(false);
  let query = $state('');
  let tab = $state<Tab>(
    untrack(() => emojiOnly)
      ? 'emoji'
      : (TAB_IDS.find((id) => id === localStorage.getItem(LAST_TAB)) ?? 'emoji'),
  );
  const current = $derived(TABS.find((entry) => entry.tab === tab)!);

  function place() {
    if (!panel) return;
    const rect = panel.getBoundingClientRect();
    const margin = 8;
    left = Math.max(margin, Math.min(x, innerWidth - rect.width - margin));
    // En tableta, por encima del teclado si está abierto.
    const foot = tablet.on ? tablet.seen.top + tablet.seen.height : innerHeight;
    top = Math.max(margin, Math.min(y - rect.height, foot - rect.height - margin));
  }

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    place();
    placed = true;
    // En tableta, buscar abriría el teclado y taparía lo que se viene a elegir.
    if (!tablet.on) void tick().then(() => search?.focus());
    visualViewport?.addEventListener('resize', place);
    const outside = (e: Event) => {
      const target = e.target as HTMLElement;
      // El botón que lo abre también lo cierra: no se cierra dos veces.
      if (!panel?.contains(target) && !target.closest?.('[data-picker-toggle]')) onclose();
    };
    addEventListener('pointerdown', outside, true);
    addEventListener('resize', place);
    return () => {
      removeEventListener('pointerdown', outside, true);
      removeEventListener('resize', place);
      visualViewport?.removeEventListener('resize', place);
      if (tablet.on) return;
      before?.focus?.();
    };
  });

  function show(next: Tab) {
    tab = next;
    query = '';
    localStorage.setItem(LAST_TAB, next);
    if (!tablet.on) search?.focus();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    // El primer Esc borra la búsqueda; el segundo cierra.
    if (query) query = '';
    else onclose();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="picker"
  class:placed
  bind:this={panel}
  use:leaves
  style:left="{left}px"
  style:top="{top}px"
  role="dialog"
  aria-label={emojiOnly ? t('Elegir un emoji') : t('Emojis, stickers y GIFs')}
  tabindex="-1"
  onkeydown={onKey}
>
  {#if !emojiOnly}
    <div class="tabs" role="tablist" aria-label={t('Qué enviar')}>
      {#each TABS as entry (entry.tab)}
        <button role="tab" aria-selected={tab === entry.tab} onclick={() => show(entry.tab)}>
          {entry.label}
        </button>
      {/each}
    </div>
  {/if}
  <div class="filter">
    <Icon name="search" size={16} />
    <input
      bind:this={search}
      type="text"
      bind:value={query}
      placeholder={current.search}
      aria-label={current.search}
      spellcheck="false"
      autocomplete="off"
    />
    {#if query}
      <button class="icon-btn" onclick={() => (query = '')} title={t('Borrar')} aria-label={t('Borrar búsqueda')}>
        <Icon name="x" size={14} />
      </button>
    {/if}
  </div>
  {#if tab === 'emoji'}
    <EmojiGrid
      {query}
      onpick={(emoji) => {
        rememberEmoji(emoji);
        onemoji(emoji);
      }}
    />
  {:else if tab === 'sticker'}
    <StickerGrid {query} onpick={(pack, sticker) => onsticker?.(pack, sticker)} />
  {:else}
    <GifGrid {query} onpick={(id) => ongif?.(id)} />
  {/if}
</div>

<style>
  .picker {
    position: fixed;
    z-index: 40;
    width: 344px;
    height: min(420px, calc(100vh - 16px));
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding-top: var(--s-2);
    overflow: hidden;
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
    visibility: hidden;
    outline: none;
  }
  .picker.placed {
    visibility: visible;
    animation: pop-in var(--enter);
  }
  .tabs {
    flex: none;
    display: flex;
    gap: 2px;
    margin: 0 var(--s-2);
    padding: 3px;
    background: var(--n-0);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .tabs button {
    flex: 1;
    height: 28px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .tabs button:hover {
    color: var(--n-8);
  }
  .tabs button[aria-selected='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .filter {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control);
    margin: 0 var(--s-2);
    padding: 0 var(--s-2) 0 var(--s-3);
    background: var(--n-0);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .filter:focus-within {
    border-color: var(--line-focus);
  }
  .filter input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  .filter input::placeholder {
    color: var(--n-6);
  }
</style>
