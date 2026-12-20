<script lang="ts">
  // Fotos enviadas seguidas, juntas en un globo. Cada una es su propio mensaje
  // y conserva lo suyo: menú, respuesta, reacciones y conversación.
  import { t, tn } from '../lib/i18n.svelte';
  import type { FileInfo, Message } from '../lib/api';
  import { rows } from '../lib/album';
  import Attachment from './Attachment.svelte';
  import Icon from './Icon.svelte';

  let {
    msgs,
    inThread,
    flashed,
    fresh,
    active,
    onview,
    onmenu,
    onmenuat,
    onreply,
    onreact,
    onthread,
  }: {
    msgs: Message[];
    /** Dentro de una conversación no se abren otras. */
    inThread: boolean;
    /** La foto a la que se acaba de saltar. */
    flashed: string | null;
    /** La recién llegada: solo ella entra con suavidad. */
    fresh: string | null;
    /** La del menú abierto. */
    active: string | null;
    onview: (file: FileInfo) => void;
    onmenu: (e: MouseEvent, msg: Message) => void;
    onmenuat: (e: MouseEvent, msg: Message, emojiOnly: boolean) => void;
    onreply: (msg: Message) => void;
    onreact: (msg: Message, emoji: string) => void;
    onthread: (msg: Message) => void;
  } = $props();

  const layout = $derived(rows(msgs) ?? []);
</script>

<div class="album">
  {#each layout as row, i (i)}
    <div class="row">
      {#each row as { msg, ratio } (msg.id)}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          id="msg-{msg.id}"
          class="tile"
          class:fresh={fresh === msg.id}
          class:flash={flashed === msg.id}
          class:active={active === msg.id}
          style:--r={ratio}
          oncontextmenu={(e) => onmenu(e, msg)}
        >
          <Attachment file={msg.file!} {onview} tiled />
          <div class="tools">
            <button
              class="wide"
              onclick={(e) => onmenuat(e, msg, true)}
              title={t('Reaccionar')}
              aria-label={t('Reaccionar')}
            >
              <Icon name="smile" size={16} />
            </button>
            <button class="wide" onclick={() => onreply(msg)} title={t('Responder')} aria-label={t('Responder')}>
              <Icon name="reply" size={16} />
            </button>
            <button
              onclick={(e) => onmenuat(e, msg, false)}
              title={t('Más acciones')}
              aria-label={t('Más acciones')}
              aria-haspopup="menu"
            >
              <Icon name="more" size={16} />
            </button>
          </div>
          {#if msg.reactions.length > 0 || (msg.thread && !inThread)}
            <div class="chips">
              {#if msg.thread && !inThread}
                {@const label = tn(msg.thread.count, 'Conversación: {n} mensaje', 'Conversación: {n} mensajes')}
                <button
                  class="chip"
                  class:unread={!!msg.thread.unread}
                  onclick={() => onthread(msg)}
                  title={label}
                  aria-label={label}
                >
                  <Icon name="thread" size={14} />
                  {msg.thread.count > 99 ? '99+' : msg.thread.count}
                </button>
              {/if}
              {#each msg.reactions as reaction (reaction.emoji)}
                <button
                  class="chip"
                  class:on={reaction.mine}
                  onclick={() => onreact(msg, reaction.emoji)}
                  title={reaction.mine ? t('Quitar tu reacción') : t('Reaccionar también')}
                  aria-pressed={reaction.mine}
                >
                  <span>{reaction.emoji}</span>
                  {reaction.count}
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/each}
</div>

<style>
  .album {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .row {
    display: flex;
    gap: 2px;
  }
  /* El ancho se reparte según la proporción de cada una: así todas las de la
     fila acaban con el mismo alto, sea cual sea el ancho de la columna. */
  .tile {
    position: relative;
    flex: var(--r) 1 0;
    min-width: 0;
    aspect-ratio: var(--r);
    container-type: inline-size;
  }
  .tile.fresh {
    animation: fade-in var(--enter-slow);
  }
  /* El salto a un mensaje marca su foto, no el grupo entero. */
  .tile::after {
    content: '';
    position: absolute;
    inset: 0;
    border: 3px solid var(--accent);
    background: var(--accent-soft);
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--d-slow) var(--ease);
  }
  .tile.flash::after {
    opacity: 1;
  }
  .tools {
    position: absolute;
    top: var(--s-1);
    right: var(--s-1);
    display: flex;
    padding: 2px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--raised);
    visibility: hidden;
    opacity: 0;
    transition:
      opacity var(--fast),
      visibility var(--fast);
  }
  .tile:hover .tools,
  .tile:focus-within .tools,
  .tile.active .tools {
    visibility: visible;
    opacity: 1;
  }
  .tools button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tools button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  /* En una foto estrecha solo cabe el menú, que lo tiene todo. */
  @container (max-width: 130px) {
    .tools .wide {
      display: none;
    }
  }
  .tools button:focus-visible,
  .chip:focus-visible {
    outline-offset: -2px;
  }
  .chips {
    position: absolute;
    left: var(--s-1);
    right: var(--s-1);
    bottom: var(--s-1);
    max-height: calc(100% - 2 * var(--s-1));
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    overflow-y: auto;
    scrollbar-width: none;
    pointer-events: none;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    height: 24px;
    padding: 0 var(--s-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-full);
    background: var(--n-2);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
    font-variant-numeric: tabular-nums;
    pointer-events: auto;
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .chip:hover {
    background: var(--n-3);
  }
  .chip.on {
    background: var(--n-4);
    border-color: var(--line-focus);
    color: var(--n-8);
  }
  .chip.unread {
    color: var(--accent);
  }
</style>
