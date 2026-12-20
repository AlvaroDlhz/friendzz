<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { leaves } from '../lib/motion';
  // Tarjeta que sale al tocar un sticker del chat: de qué pack es y
  // guardarlo entre los míos.
  import { onMount, tick } from 'svelte';
  import type { Message } from '../lib/api';
  import { app, message as errorText } from '../lib/state.svelte';
  import { stickers } from '../lib/stickers.svelte';

  let {
    msg,
    x,
    y,
    onclose,
  }: {
    msg: Message;
    x: number;
    y: number;
    onclose: () => void;
  } = $props();

  let card = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);
  let placed = $state(false);
  let saving = $state(false);

  if (!stickers.loaded) stickers.load().catch(() => {});

  const info = $derived(msg.sticker!);
  const owned = $derived(stickers.has(info.pack));

  onMount(() => {
    const rect = card!.getBoundingClientRect();
    const margin = 8;
    left = Math.max(margin, Math.min(x, innerWidth - rect.width - margin));
    top = Math.max(margin, Math.min(y, innerHeight - rect.height - margin));
    placed = true;
    void tick().then(() => card?.querySelector<HTMLElement>('button')?.focus());
    const outside = (e: Event) => {
      if (!card?.contains(e.target as Node)) onclose();
    };
    addEventListener('pointerdown', outside, true);
    addEventListener('wheel', onclose, { passive: true });
    addEventListener('resize', onclose);
    return () => {
      removeEventListener('pointerdown', outside, true);
      removeEventListener('wheel', onclose);
      removeEventListener('resize', onclose);
    };
  });

  async function save() {
    if (saving || !app.chatId) return;
    saving = true;
    try {
      await stickers.save(app.chatId, msg.id);
      app.notify(t('«{name}» guardado en tus stickers', { name: info.packName }));
      onclose();
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      saving = false;
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="card"
  class:placed
  bind:this={card}
  use:leaves
  style:left="{left}px"
  style:top="{top}px"
  role="dialog"
  aria-label={t('Pack de stickers {name}', { name: info.packName })}
  tabindex="-1"
  onkeydown={(e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      onclose();
    }
  }}
>
  <p class="kind">{t('Pack de stickers')}</p>
  <p class="name">{info.packName}</p>
  {#if owned?.mine}
    <p class="note">{t('Es uno de tus packs.')}</p>
  {:else if owned}
    <p class="note">{owned.ready ? t('Ya está en tus stickers.') : t('Guardándolo…')}</p>
  {:else}
    <button class="btn primary" onclick={save} disabled={saving}>
      {saving ? t('Guardando…') : t('Guardar pack')}
    </button>
  {/if}
</div>

<style>
  .card {
    position: fixed;
    z-index: 20;
    width: 220px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: var(--s-3);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
    visibility: hidden;
    outline: none;
  }
  .card.placed {
    visibility: visible;
    animation: pop-in var(--enter);
  }
  p {
    margin: 0;
  }
  .kind {
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .note {
    margin-top: var(--s-2);
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .btn {
    margin-top: var(--s-3);
  }
</style>
