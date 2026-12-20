<script lang="ts" module>
  export interface ComposerOption {
    id: string;
    icon: string;
    label: string;
    hint: string;
    /** Aún sin funcionalidad: se muestra con la marca «Pronto». */
    soon?: boolean;
  }
</script>

<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Menú que se abre hacia arriba desde un botón de la barra de escritura, o
  // hacia abajo si encima no cabe. Con `at`, junto al cursor.
  import { onMount, tick } from 'svelte';
  import { leaves } from '../lib/motion';
  import Icon from './Icon.svelte';

  let {
    title,
    options,
    anchor,
    end = false,
    at,
    onpick,
    onclose,
  }: {
    title: string;
    options: ComposerOption[];
    /** Botón desde el que se abre. */
    anchor: HTMLElement;
    /** Alineado por la derecha con el botón, si este está en ese borde. */
    end?: boolean;
    /** Dónde se hizo clic derecho. */
    at?: { x: number; y: number };
    onpick: (option: ComposerOption) => void;
    onclose: () => void;
  } = $props();

  let menu = $state<HTMLElement>();
  let left = $state(0);
  let bottom = $state(0);
  let placed = $state(false);

  onMount(() => {
    const from = anchor.getBoundingClientRect();
    const rect = menu!.getBoundingClientRect();
    left = Math.max(8, Math.min(end ? from.right - rect.width : from.left, innerWidth - rect.width - 8));
    const above = from.top - 8 - rect.height;
    bottom = above >= 8 ? innerHeight - from.top + 8 : innerHeight - from.bottom - 8 - rect.height;
    if (at) {
      left = Math.max(8, Math.min(at.x, innerWidth - rect.width - 8));
      bottom = Math.max(8, innerHeight - at.y - rect.height);
    }
    placed = true;
    // El foco solo se puede poner cuando el menú ya es visible.
    void tick().then(() => menu?.querySelector<HTMLElement>('button')?.focus());

    const outside = (e: Event) => {
      const target = e.target as Node;
      if (!menu?.contains(target) && (at || !anchor.contains(target))) onclose();
    };
    addEventListener('pointerdown', outside, true);
    addEventListener('resize', onclose);
    addEventListener('blur', onclose);
    return () => {
      removeEventListener('pointerdown', outside, true);
      removeEventListener('resize', onclose);
      removeEventListener('blur', onclose);
    };
  });

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      // Antes de cerrar: después, el botón de origen ya no se conoce.
      anchor.focus();
      onclose();
      return;
    }
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step || !menu) return;
    e.preventDefault();
    const items = Array.from(menu.querySelectorAll<HTMLElement>('button'));
    const i = items.indexOf(document.activeElement as HTMLElement);
    items[(i + step + items.length) % items.length]?.focus();
  }
</script>

<div
  class="menu"
  class:placed
  bind:this={menu}
  use:leaves
  style:left="{left}px"
  style:bottom="{bottom}px"
  role="menu"
  aria-label={title}
  tabindex="-1"
  onkeydown={onKey}
  oncontextmenu={(e) => e.preventDefault()}
>
  <span class="label">{title}</span>
  {#each options as option (option.id)}
    <button
      role="menuitem"
      onclick={() => {
        onpick(option);
        onclose();
      }}
    >
      <span class="icon"><Icon name={option.icon} size={18} /></span>
      <span class="text">
        <span class="name">{option.label}</span>
        <span class="hint">{option.hint}</span>
      </span>
      {#if option.soon}<span class="soon">{t('Pronto')}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 20;
    width: 280px;
    display: flex;
    flex-direction: column;
    padding: var(--s-1);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
    visibility: hidden;
  }
  .menu.placed {
    visibility: visible;
    transform-origin: bottom left;
    animation: pop-in var(--enter);
  }
  .label {
    padding: var(--s-2) var(--s-2) var(--s-1);
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  button {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2);
    border-radius: var(--r-sm);
    text-align: left;
    transition: background var(--fast);
  }
  button:hover,
  button:focus-visible {
    background: var(--n-3);
    outline: none;
  }
  .icon {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-sm);
    background: var(--n-3);
    border: 1px solid var(--line);
    color: var(--n-7);
  }
  button:hover .icon,
  button:focus-visible .icon {
    background: var(--n-4);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.3;
  }
  .name {
    color: var(--n-8);
    font-weight: var(--w-medium);
  }
  .hint {
    font-size: var(--t-xs);
  }
  .soon {
    flex: none;
    padding: 2px var(--s-2);
    border-radius: var(--r-full);
    background: var(--n-3);
    color: var(--n-6);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
  }
</style>
