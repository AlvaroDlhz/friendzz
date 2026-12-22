<script lang="ts">
  import { i18n, t } from '../lib/i18n.svelte';
  // Todos los emojis, por grupos, con los usados hace poco arriba.
  import Skeleton from './Skeleton.svelte';
  import { emojiGroups, fold, recentEmojis, type EmojiGroup } from '../lib/emoji';

  let { query, onpick }: { query: string; onpick: (emoji: string) => void } = $props();

  /** Un emoji que representa a cada grupo en la fila de accesos. */
  const MARKS = ['😀', '👋', '🐻', '🍔', '✈️', '⚽', '💡', '🔣', '🏳️'];

  let groups = $state<EmojiGroup[] | null>(null);
  let failed = $state(false);
  let recent = $state(recentEmojis());
  let scroller = $state<HTMLDivElement>();

  // Los nombres van en el idioma de la app.
  $effect(() => {
    const locale = i18n.locale;
    failed = false;
    emojiGroups(locale).then(
      (g) => locale === i18n.locale && (groups = g),
      () => locale === i18n.locale && (failed = true),
    );
  });

  const names = $derived(
    new Map((groups ?? []).flatMap((g) => g.emojis.map((e) => [e[0], e[1]] as const))),
  );
  const found = $derived.by(() => {
    const words = fold(query).split(/\s+/).filter(Boolean);
    if (!groups || words.length === 0) return null;
    return groups.flatMap((g) => g.emojis.filter((e) => words.every((w) => e[2].includes(w))));
  });

  function pick(emoji: string) {
    onpick(emoji);
    recent = [emoji, ...recent.filter((e) => e !== emoji)];
  }

  function jump(id: string) {
    scroller?.querySelector(`[data-group="${id}"]`)?.scrollIntoView({ block: 'start' });
  }
</script>

{#if failed}
  <p class="state">{t('No se pudieron cargar los emojis.')}</p>
{:else if !groups}
  <Skeleton shape="emojis" />
{:else if found}
  <div class="scroll">
    {#if found.length === 0}
      <p class="state">{t('Ningún emoji coincide con «{query}».', { query: query.trim() })}</p>
    {:else}
      <div class="grid">
        {#each found as e (e[0])}
          <button onclick={() => pick(e[0])} title={e[1]} aria-label={e[1]}>{e[0]}</button>
        {/each}
      </div>
    {/if}
  </div>
{:else}
  <nav aria-label={t('Grupos de emojis')}>
    {#if recent.length > 0}
      <button onclick={() => jump('recent')} title={t('Usados hace poco')} aria-label={t('Usados hace poco')}>
        🕒
      </button>
    {/if}
    {#each groups as g, i (g.name)}
      <button onclick={() => jump(String(i))} title={g.name} aria-label={g.name}>{MARKS[i]}</button>
    {/each}
  </nav>
  <div class="scroll" bind:this={scroller}>
    {#if recent.length > 0}
      <section data-group="recent">
        <h3>{t('Usados hace poco')}</h3>
        <div class="grid">
          {#each recent as emoji (emoji)}
            <button
              onclick={() => pick(emoji)}
              title={names.get(emoji) ?? emoji}
              aria-label={names.get(emoji) ?? emoji}
            >
              {emoji}
            </button>
          {/each}
        </div>
      </section>
    {/if}
    {#each groups as g, i (g.name)}
      <section data-group={i} class="lazy" style:--rows={Math.ceil(g.emojis.length / 8)}>
        <h3>{g.name}</h3>
        <div class="grid">
          {#each g.emojis as e (e[0])}
            <button onclick={() => pick(e[0])} title={e[1]} aria-label={e[1]}>{e[0]}</button>
          {/each}
        </div>
      </section>
    {/each}
  </div>
{/if}

<style>
  nav {
    flex: none;
    display: flex;
    justify-content: space-between;
    padding: 0 var(--s-2) var(--s-1);
    border-bottom: 1px solid var(--line);
  }
  nav button {
    width: 30px;
    height: 30px;
    border-radius: var(--r-sm);
    font-size: 16px;
    filter: grayscale(1);
    opacity: 0.7;
    transition:
      filter var(--fast),
      opacity var(--fast),
      background var(--fast);
  }
  nav button:hover,
  nav button:focus-visible {
    filter: none;
    opacity: 1;
    background: var(--n-3);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 var(--s-2) var(--s-2);
  }
  /* Los grupos que no se ven no se pintan hasta que hace falta. */
  .lazy {
    content-visibility: auto;
    contain-intrinsic-size: auto calc(var(--rows) * 36px + 32px);
  }
  h3 {
    position: sticky;
    top: 0;
    z-index: 1;
    margin: 0;
    padding: var(--s-2) var(--s-1) var(--s-1);
    background: var(--raised);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  h3::first-letter {
    text-transform: uppercase;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
  }
  .grid button {
    height: 36px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    font-size: 22px;
    line-height: 1;
    transition: background var(--fast);
  }
  .grid button:hover,
  .grid button:focus-visible {
    background: var(--n-3);
  }
  .state {
    flex: 1;
    display: grid;
    place-items: center;
    margin: 0;
    padding: var(--s-5);
    text-align: center;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
</style>
