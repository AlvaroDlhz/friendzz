<script lang="ts">
  // Panel flotante para elegir un emoji, un sticker o un GIF. Se abre
  // encima del punto que se le indica y se cierra al pulsar fuera.
  import { onMount, tick, untrack } from 'svelte';
  import { rememberEmoji } from '../lib/emoji';
  import EmojiGrid from './EmojiGrid.svelte';
  import GifGrid from './GifGrid.svelte';
  import Icon from './Icon.svelte';
  import StickerGrid from './StickerGrid.svelte';

  type Tab = 'emoji' | 'sticker' | 'gif';
  const TABS: { tab: Tab; label: string; search: string }[] = [
    { tab: 'emoji', label: 'Emojis', search: 'Buscar emojis' },
    { tab: 'sticker', label: 'Stickers', search: 'Buscar stickers' },
    { tab: 'gif', label: 'GIFs', search: 'Buscar GIFs' },
  ];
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
      : (TABS.find((t) => t.tab === localStorage.getItem(LAST_TAB))?.tab ?? 'emoji'),
  );
  const current = $derived(TABS.find((t) => t.tab === tab)!);

  function place() {
    if (!panel) return;
    const rect = panel.getBoundingClientRect();
    const margin = 8;
    left = Math.max(margin, Math.min(x, innerWidth - rect.width - margin));
    top = Math.max(margin, Math.min(y - rect.height, innerHeight - rect.height - margin));
  }

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    place();
    placed = true;
    void tick().then(() => search?.focus());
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
      before?.focus?.();
    };
  });

  function show(next: Tab) {
    tab = next;
    query = '';
    localStorage.setItem(LAST_TAB, next);
    search?.focus();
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
  style:left="{left}px"
  style:top="{top}px"
  role="dialog"
  aria-label={emojiOnly ? 'Elegir un emoji' : 'Emojis, stickers y GIFs'}
  tabindex="-1"
  onkeydown={onKey}
>
  {#if !emojiOnly}
    <div class="tabs" role="tablist" aria-label="Qué enviar">
      {#each TABS as t (t.tab)}
        <button role="tab" aria-selected={tab === t.tab} onclick={() => show(t.tab)}>
          {t.label}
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
      <button class="icon-btn" onclick={() => (query = '')} title="Borrar" aria-label="Borrar búsqueda">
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
    background: var(--n-1);
    border: 1px solid var(--n-3);
    border-radius: var(--r-md);
    box-shadow:
      0 2px 6px rgb(0 0 0 / 0.3),
      0 12px 32px rgb(0 0 0 / 0.35);
    visibility: hidden;
    outline: none;
  }
  .picker.placed {
    visibility: visible;
  }
  .tabs {
    flex: none;
    display: flex;
    gap: var(--s-1);
    padding: 0 var(--s-2);
  }
  .tabs button {
    flex: 1;
    height: 30px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: 600;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tabs button:hover {
    color: var(--n-8);
  }
  .tabs button[aria-selected='true'] {
    background: var(--n-3);
    color: var(--n-8);
  }
  .filter {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 34px;
    margin: 0 var(--s-2);
    padding: 0 var(--s-2) 0 var(--s-3);
    background: var(--n-0);
    border: 1px solid var(--n-3);
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .filter:focus-within {
    border-color: var(--n-5);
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
