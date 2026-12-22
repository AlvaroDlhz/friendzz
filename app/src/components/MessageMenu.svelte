<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Menú flotante de un mensaje: el del clic derecho y el de los botones
  // que aparecen al pasar el ratón.
  import { onMount, tick } from 'svelte';
  import type { Message } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { leaves } from '../lib/motion';
  import { tablet } from '../lib/tablet.svelte';
  import Icon from './Icon.svelte';

  const EMOJIS = ['👍', '❤️', '😂', '😮', '😢', '🙏', '🔥', '🎉'];

  let {
    msg,
    x,
    y,
    emojiOnly = false,
    moderated = false,
    onreact,
    onmore,
    onreply,
    onthread,
    oncopy,
    onedit,
    ondelete,
    onclose,
  }: {
    msg: Message;
    x: number;
    y: number;
    /** Solo la fila de reacciones (botón de reaccionar). */
    emojiOnly?: boolean;
    /** Modero este servidor y puedo quitar este mensaje, que no es mío. */
    moderated?: boolean;
    onreact: (emoji: string) => void;
    /** Abrir la lista entera de emojis. */
    onmore: () => void;
    onreply: () => void;
    /** Abrir la conversación del mensaje; ausente donde no las hay. */
    onthread?: () => void;
    oncopy: () => void;
    onedit: () => void;
    ondelete: () => void;
    onclose: () => void;
  } = $props();

  let menu = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);
  let placed = $state(false);

  onMount(() => {
    // Se coloca junto al cursor sin salirse de la ventana.
    const rect = menu!.getBoundingClientRect();
    const margin = 8;
    left = Math.max(margin, Math.min(x, innerWidth - rect.width - margin));
    top = Math.max(margin, Math.min(y, innerHeight - rect.height - margin));
    placed = true;
    // El foco solo se puede poner cuando el menú ya es visible.
    void tick().then(() => menu?.querySelector<HTMLElement>('button')?.focus());

    const outside = (e: Event) => {
      if (!menu?.contains(e.target as Node)) onclose();
    };
    addEventListener('pointerdown', outside, true);
    addEventListener('wheel', onclose, { passive: true });
    addEventListener('resize', onclose);
    addEventListener('blur', onclose);
    return () => {
      removeEventListener('pointerdown', outside, true);
      removeEventListener('wheel', onclose);
      removeEventListener('resize', onclose);
      removeEventListener('blur', onclose);
    };
  });

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onclose();
      return;
    }
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
    if (!step || !menu) return;
    e.preventDefault();
    const items = Array.from(menu.querySelectorAll<HTMLElement>('button'));
    const i = items.indexOf(document.activeElement as HTMLElement);
    items[(i + step + items.length) % items.length]?.focus();
  }

  function pick(action: () => void) {
    // La acción va primero: al cerrar, el mensaje deja de estar disponible.
    return () => {
      action();
      onclose();
    };
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="menu"
  class:placed
  bind:this={menu}
  use:leaves
  style:left="{left}px"
  style:top="{top}px"
  role="menu"
  tabindex="-1"
  onkeydown={onKey}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#if tablet.phone}
    <!-- El menú sale abajo, lejos del mensaje: aquí se dice de cuál es. -->
    <p class="about">
      <strong>{msg.mine ? (app.me?.name ?? msg.authorName) : msg.authorName}</strong>
      <span>{msg.sticker ? t('Sticker') : msg.text || (msg.file?.name ?? '')}</span>
    </p>
  {/if}
  <div class="emojis" class:only={emojiOnly}>
    {#each emojiOnly ? EMOJIS : EMOJIS.slice(0, 6) as emoji (emoji)}
      {@const mine = msg.reactions.some((r) => r.emoji === emoji && r.mine)}
      <button
        role="menuitem"
        class:mine
        onclick={pick(() => onreact(emoji))}
        title={mine ? t('Quitar reacción') : t('Reaccionar')}
        aria-label={mine
          ? t('Quitar la reacción {emoji}', { emoji })
          : t('Reaccionar con {emoji}', { emoji })}
      >
        {emoji}
      </button>
    {/each}
    <button
      role="menuitem"
      class="more"
      onclick={pick(onmore)}
      title={t('Más emojis')}
      aria-label={t('Reaccionar con otro emoji')}
    >
      <Icon name="plus" size={18} />
    </button>
  </div>
  {#if !emojiOnly}
    <div class="items">
      <button role="menuitem" onclick={pick(onreply)}><Icon name="reply" size={16} /> {t('Responder')}</button>
      {#if onthread}
        <button role="menuitem" onclick={pick(onthread)}>
          <Icon name="thread" size={16} />
          {msg.thread ? t('Abrir conversación') : t('Iniciar conversación')}
        </button>
      {/if}
      {#if msg.text}
        <button role="menuitem" onclick={pick(oncopy)}>
          <Icon name="copy" size={16} /> {t('Copiar texto')}
        </button>
      {/if}
      {#if msg.mine}
        {#if msg.text && !msg.poll}
          <button role="menuitem" onclick={pick(onedit)}>
            <Icon name="pencil" size={16} /> {t('Editar')}
          </button>
        {/if}
        <button role="menuitem" class="danger" onclick={pick(ondelete)}>
          <Icon name="trash" size={16} /> {t('Eliminar')}
        </button>
      {:else if moderated}
        <button role="menuitem" class="danger" onclick={pick(ondelete)}>
          <Icon name="trash" size={16} /> {t('Eliminar')}
        </button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 20;
    min-width: 200px;
    padding: var(--s-1);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
    visibility: hidden;
  }
  .menu.placed {
    visibility: visible;
    transform-origin: top left;
    animation: pop-in var(--enter);
  }
  .about {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0 0 var(--s-2);
    padding: var(--s-2) var(--s-3);
    border-left: 3px solid var(--n-6);
    color: var(--n-6);
    font-size: var(--t-sm);
    line-height: 1.35;
  }
  .about strong {
    color: var(--n-8);
  }
  .about span {
    display: -webkit-box;
    overflow: hidden;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow-wrap: anywhere;
  }
  .emojis {
    display: flex;
    gap: 2px;
    padding-bottom: var(--s-1);
    margin-bottom: var(--s-1);
    border-bottom: 1px solid var(--line);
  }
  .emojis.only {
    padding: 0;
    margin: 0;
    border: 0;
  }
  .emojis button {
    flex: 1;
    display: grid;
    place-items: center;
    min-width: 32px;
    height: 32px;
    border-radius: var(--r-sm);
    font-size: 18px;
    line-height: 1;
    transition: background var(--fast);
  }
  .emojis button:hover,
  .emojis button:focus-visible {
    background: var(--n-3);
  }
  .emojis button.more {
    color: var(--n-6);
  }
  .emojis button.mine {
    background: var(--n-4);
  }
  .items {
    display: flex;
    flex-direction: column;
  }
  .items button {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: var(--row);
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-7);
    text-align: left;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .items button:hover,
  .items button:focus-visible {
    background: var(--n-3);
    color: var(--n-8);
    outline: none;
  }
  .items button.danger {
    color: var(--danger);
  }
  .items button.danger:hover,
  .items button.danger:focus-visible {
    background: var(--danger-soft);
    color: var(--danger);
  }
</style>
