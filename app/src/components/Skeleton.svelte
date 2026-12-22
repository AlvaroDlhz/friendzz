<script lang="ts" module>
  /** Lo que se espera antes de enseñarlo: una carga corta no debe parpadear. */
  const PATIENCE = 150;
  /** Siluetas a la vista, y cuándo se fue la última. */
  let visible = 0;
  let gone = -Infinity;

  /** Anchos de las barras de texto, en %: variados, pero siempre los mismos. */
  const WIDTHS = [62, 44, 78, 53, 70, 38, 66, 49];
  const wide = (i: number) => `${WIDTHS[i % WIDTHS.length]}%`;

  /** Una conversación cualquiera: de quién es cada globo, su ancho y sus renglones. */
  const TALK = [
    { mine: false, head: true, w: 46, lines: 1 },
    { mine: false, head: false, w: 58, lines: 2 },
    { mine: true, head: true, w: 34, lines: 1 },
    { mine: false, head: true, w: 38, lines: 1 },
    { mine: true, head: true, w: 52, lines: 2 },
    { mine: true, head: false, w: 26, lines: 1 },
    { mine: false, head: true, w: 60, lines: 3 },
    { mine: false, head: false, w: 30, lines: 1 },
    { mine: true, head: true, w: 42, lines: 1 },
    { mine: false, head: true, w: 50, lines: 2 },
  ];
  /** Cuántos mensajes caben en la pantalla más alta; los que sobran se recortan. */
  const SCREEN = 24;
  const range = (n: number) => Array.from({ length: n }, (_, i) => i);
</script>

<script lang="ts">
  // La silueta de lo que está cargando, con el aspecto de la entrada de la app
  // (`lib/entrance.ts`) pero en CSS. Ocupa su sitio desde el principio, se ve
  // solo si la carga se alarga y, cuando llega el contenido, se disuelve encima
  // de él: nunca lo hace esperar.
  import { t } from '../lib/i18n.svelte';

  let {
    shape = 'fill',
    count = 6,
    tiles = [],
    quiet = shape === 'fill',
  }: {
    /** `fill` cubre la pieza donde está, con sus mismas esquinas. */
    shape?:
      | 'fill'
      | 'messages'
      | 'older'
      | 'files'
      | 'feed'
      | 'gifs'
      | 'emojis'
      | 'pane'
      | 'box'
      | 'blank'
      | 'rows'
      | 'channels'
      | 'fields'
      | 'lines'
      | 'drop'
      | 'chat';
    count?: number;
    /** Solo en `feed`: las proporciones de cada columna, de arriba abajo. */
    tiles?: number[][];
    /** Sin aviso para lectores de pantalla: cuando ya lo da otra pieza. */
    quiet?: boolean;
  } = $props();

  let shown = $state(false);
  /** Sigue a otra que ya se veía (el servidor, y luego sus mensajes): sin volver a empezar. */
  let follows = $state(false);

  function dissolves(node: HTMLElement) {
    let box: DOMRect | null = null;
    /** Lo que se ve de ella: el resto queda fuera de la lista donde está. */
    let clip = '';
    let host: Element = document.body;
    let sizes: ResizeObserver | null = null;
    const timer = setTimeout(show, PATIENCE);
    if (visible > 0 || performance.now() - gone < 60) {
      follows = true;
      show();
    }
    /** Desplazada, ya no está donde se midió: se quita sin disolverse. */
    function moved(e: Event) {
      if ((e.target as Node).contains(node)) box = null;
    }
    function show() {
      if (shown) return;
      shown = true;
      visible++;
      // Dentro de una ventana, la copia va con ella: el resto queda debajo.
      host = node.closest('dialog') ?? document.body;
      // Al quitarse ya no tiene medidas: se apuntan antes.
      sizes = new ResizeObserver(() => {
        const a = (box = node.getBoundingClientRect());
        const cut = [0, 0, 0, 0];
        for (let el = node.parentElement; el && el !== document.body; el = el.parentElement) {
          if (getComputedStyle(el).overflow === 'visible') continue;
          const b = el.getBoundingClientRect();
          [b.top - a.top, a.right - b.right, a.bottom - b.bottom, b.left - a.left].forEach((v, i) => {
            cut[i] = Math.max(cut[i], v);
          });
        }
        clip = `inset(${cut.map((v) => `${v}px`).join(' ')})`;
      });
      sizes.observe(node);
      document.addEventListener('scroll', moved, { capture: true, passive: true });
    }
    return {
      destroy() {
        clearTimeout(timer);
        sizes?.disconnect();
        document.removeEventListener('scroll', moved, { capture: true });
        if (shown) {
          visible--;
          gone = performance.now();
        }
        if (!box?.width || document.hidden || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
        const ghost = node.cloneNode(true) as HTMLElement;
        ghost.querySelector('.said')?.remove();
        ghost.setAttribute('aria-hidden', 'true');
        ghost.classList.add('ghost');
        Object.assign(ghost.style, {
          left: `${box.left}px`,
          top: `${box.top}px`,
          width: `${box.width}px`,
          height: `${box.height}px`,
          clipPath: clip,
        });
        host.append(ghost);
        ghost.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 190, easing: 'ease-out', fill: 'forwards' });
        // Con reloj y no al acabar la animación: en segundo plano no avanza.
        setTimeout(() => ghost.remove(), 190);
      },
    };
  }
</script>

{#snippet bar(i: number, width: string, small = false)}
  <span class="grain bar" class:small style:--i={i} style:width></span>
{/snippet}

{#snippet talk(rows: number)}
  {#each range(rows) as i (i)}
    {@const m = TALK[i % TALK.length]!}
    <span class="msg" class:mine={m.mine} class:head={m.head}>
      {#if !m.mine}
        {#if m.head}<span class="grain face" style:--i={i}></span>{:else}<span class="face"></span>{/if}
      {/if}
      <span class="grain bubble" style:--i={i} style:width="{m.w}%" style:--lines={m.lines}></span>
    </span>
  {/each}
{/snippet}

<span class="skeleton {shape}" class:shown class:follows use:dissolves>
  {#if !quiet}<span class="said" role="status">{shown ? t('Cargando…') : ''}</span>{/if}
  <span class="shape" aria-hidden="true">
    {#if shape === 'fill' || shape === 'pane' || shape === 'box'}
      <span class="grain all" style:--i={0}></span>
    {:else if shape === 'messages' || shape === 'older'}
      {@render talk(shape === 'older' ? 6 : SCREEN)}
    {:else if shape === 'chat'}
      <span class="top"><span class="grain title" style:--i={0}></span></span>
      <span class="body">{@render talk(SCREEN)}</span>
      <span class="grain composer" style:--i={SCREEN}></span>
    {:else if shape === 'files' || shape === 'rows'}
      {#each range(count) as i (i)}
        <span class="card">
          {#if shape === 'files'}<span class="grain glyph" style:--i={i}></span>{/if}
          <span class="text">{@render bar(i, wide(i))}{@render bar(i, wide(i + 3), true)}</span>
          <span class="grain button" style:--i={i}></span>
        </span>
      {/each}
    {:else if shape === 'feed'}
      {#each tiles as col, i (i)}
        <span class="col">
          {#each col as ratio, row (row)}
            <span class="grain tile" style:--i={row * 2} style:aspect-ratio={ratio}></span>
          {/each}
        </span>
      {/each}
    {:else if shape === 'gifs' || shape === 'emojis'}
      {@const cols = { gifs: 2, emojis: 8 }[shape]}
      {#if shape !== 'gifs'}<span class="tabs">{#each range(8) as i (i)}<span class="grain tab" style:--i={0}></span>{/each}</span>{/if}
      <span class="heading">{@render bar(1, '28%', true)}</span>
      <span class="grid" style:--cols={cols}>
        {#each range(cols * { gifs: 4, emojis: 9 }[shape]) as i (i)}
          <span class="cell"><span class="grain" style:--i={Math.floor(i / cols) + 1}></span></span>
        {/each}
      </span>
    {:else if shape === 'channels'}
      {#each range(count) as i (i)}
        <span class="row"><span class="grain icon" style:--i={i}></span>{@render bar(i, wide(i))}</span>
      {/each}
    {:else if shape === 'fields'}
      {#each range(count) as i (i)}
        <span class="label">{@render bar(i * 2, '18%', true)}</span>
        <span class="grain input" style:--i={i * 2 + 1}></span>
      {/each}
    {:else if shape === 'lines'}
      {#each range(count) as i (i)}{@render bar(i, wide(i + 2))}{/each}
    {:else if shape === 'drop'}
      <span class="grain" style:--i={0}></span>
    {/if}
  </span>
</span>

<style>
  .skeleton {
    display: block;
    pointer-events: none;
  }
  /* Todo va en `span`: también tiene que caber dentro de un botón. */
  .shape,
  .shape span {
    display: block;
    flex: none;
  }
  .said {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  /* Cuadraditos de 2 px (la trama tiene 64 de lado) de casi negro. */
  .shape .grain {
    border-radius: var(--r-xs);
    background: var(--grain) var(--base, var(--grain-3));
    background-size: 128px 128px;
    image-rendering: pixelated;
    visibility: hidden;
  }
  /* De arriba abajo; lo que está a la misma altura entra junto. */
  .shown .grain {
    visibility: visible;
    animation: fade-in var(--d-slow) var(--ease-out) calc(var(--i) * 18ms) backwards;
  }
  /* Respira todo a la vez, en una sola capa. Las que cubren una sola pieza se
     quedan quietas: puede haber muchas y esperar días a que alguien se conecte. */
  .shown:not(.fill) > .shape {
    animation: breathe 1.8s ease-in-out 0.6s infinite alternate;
  }
  @keyframes breathe {
    to {
      opacity: 0.62;
    }
  }
  .skeleton:global(.ghost) {
    position: fixed;
    z-index: 8;
    margin: 0;
    overflow: hidden;
  }
  .follows .grain,
  .skeleton:global(.ghost) .grain {
    animation: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .shown .grain,
    .shown:not(.fill) > .shape {
      animation: none;
    }
  }

  /* El selector y las ventanas son más claros que el chat: sin esto no se verían. */
  .gifs,
  .emojis,
  .pane,
  .box,
  .fields,
  .lines,
  .rows {
    --base: var(--n-3);
  }

  .shape .bar {
    height: 10px;
    border-radius: 4px;
  }
  .shape .bar.small {
    height: 8px;
  }

  /* La pieza entera */
  .fill,
  .fill .shape,
  .fill .all {
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }

  /* Mensajes: los mismos anchos, huecos y esquinas que en `Chat.svelte`. */
  .messages {
    flex: 1;
    min-height: 0;
    width: 100%;
    max-width: 920px;
    margin: 0 auto;
    padding: 0 var(--s-4) var(--s-2);
    overflow: hidden;
  }
  .messages .shape,
  .older .shape,
  .chat .body {
    display: flex;
    flex-direction: column;
  }
  /* Como la conversación: pegados abajo, y lo que no cabe se corta arriba. */
  .messages .shape {
    height: 100%;
    justify-content: flex-end;
  }
  .older {
    margin-bottom: var(--s-4);
  }
  .shape .msg {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    margin-top: 2px;
  }
  .shape .msg.head {
    margin-top: var(--s-3);
  }
  .shape .msg.mine {
    justify-content: flex-end;
  }
  .shape .face {
    width: 32px;
    height: 32px;
    border-radius: 9px;
  }
  .shape .face:not(.grain) {
    height: 0;
  }
  .shape .bubble {
    max-width: 560px;
    height: calc(var(--lines) * 21px + 18px);
    border-radius: var(--r-lg);
  }
  .head:not(.mine) .bubble {
    border-top-left-radius: var(--r-xs);
  }
  .head.mine .bubble {
    border-top-right-radius: var(--r-xs);
  }

  /* El chat entero, mientras se abre un servidor */
  .chat {
    flex: 1;
    min-width: 0;
    height: 100%;
  }
  .chat .shape {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .chat .top {
    display: flex;
    align-items: center;
    height: var(--top-h);
    padding: 0 var(--s-4);
    border-bottom: 1px solid var(--line);
  }
  .chat .title {
    width: 140px;
    height: 12px;
  }
  .chat .body {
    flex: 1;
    min-height: 0;
    justify-content: flex-end;
    width: 100%;
    max-width: 920px;
    margin: 0 auto;
    padding: var(--s-4) var(--s-4) var(--s-2);
    overflow: hidden;
  }
  .chat .composer {
    height: 48px;
    margin: 0 var(--s-4) var(--s-4);
    border-radius: var(--r-lg);
  }

  /* Fichas en lista: archivos, enlaces e invitaciones */
  .files {
    max-width: 760px;
    margin: 0 auto;
  }
  .files .shape,
  .rows .shape {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .rows .shape {
    gap: 2px;
  }
  .shape .card {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    visibility: hidden;
  }
  .shown .card {
    visibility: visible;
  }
  .rows .card {
    min-height: 48px;
    padding: var(--s-1) var(--s-3);
    border-radius: var(--r-sm);
  }
  .shape .glyph {
    width: 40px;
    height: 40px;
    border-radius: var(--r-sm);
  }
  .shape .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .shape .button {
    width: 92px;
    height: 28px;
    border-radius: var(--r-sm);
  }

  /* Fotos por columnas */
  .feed .shape {
    display: flex;
    align-items: flex-start;
    gap: var(--s-3);
  }
  .feed .col {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  .feed .tile {
    border-radius: var(--r-md);
  }

  /* GIF y emojis: el hueco del selector no cambia de alto. */
  .gifs,
  .emojis {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
  .shape .tabs {
    display: flex;
    justify-content: space-between;
    padding: 0 var(--s-2) var(--s-1);
    border-bottom: 1px solid var(--line);
  }
  .shape .tab {
    width: 22px;
    height: 22px;
    margin: 4px;
    border-radius: var(--r-sm);
  }
  .shape .heading {
    padding: var(--s-3) var(--s-3) var(--s-2);
  }
  .shape .grid {
    display: grid;
    grid-template-columns: repeat(var(--cols), 1fr);
    padding: 0 var(--s-2);
  }
  .gifs .grid {
    gap: var(--s-1);
  }
  .gifs .grain:not(.bar) {
    height: 104px;
    border-radius: var(--r-md);
  }
  .emojis .cell {
    height: 36px;
    display: grid;
    place-items: center;
  }
  .emojis .cell .grain {
    width: 22px;
    height: 22px;
    border-radius: 50%;
  }

  /* Cuando aún no se sabe si habrá algo: una sola pieza, sin prometer nada. */
  .pane {
    flex: 1;
    min-height: 0;
    padding: var(--s-2);
  }
  .box {
    height: 76px;
  }
  .pane .shape,
  .pane .all,
  .box .shape,
  .box .all {
    height: 100%;
  }
  .pane .all,
  .box .all {
    border-radius: var(--r-md);
  }
  /* Solo el aviso para lectores de pantalla */
  .blank {
    position: absolute;
  }

  /* Canales y miembros */
  .channels {
    flex: 1;
    min-height: 0;
    padding: var(--s-1) 0;
  }
  .channels .row {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--row);
    padding: 0 var(--s-2);
  }
  .channels .icon {
    width: 18px;
    height: 18px;
  }

  /* Ajustes */
  .fields .label {
    padding: var(--s-2) 0;
  }
  .fields .input {
    height: var(--control);
    border-radius: var(--r-sm);
  }
  .lines .shape {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    padding: var(--s-1) 0;
  }

  /* El recuadro donde se sueltan archivos en el conversor */
  .drop {
    width: 100%;
    max-width: 920px;
    margin: 0 auto;
    padding: var(--s-4);
  }
  .drop .grain {
    height: 220px;
    border-radius: var(--r-lg);
  }
</style>
