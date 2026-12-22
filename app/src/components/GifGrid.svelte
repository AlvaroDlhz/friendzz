<script lang="ts" module>
  /** Si la última vez había alguno; hasta la primera, no se sabe. */
  let had: boolean | undefined;
</script>

<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Pestaña de GIFs: mis favoritos y los que han pasado por mis chats.
  import { call, fileUrl, type FileInfo } from '../lib/api';
  import { fold } from '../lib/emoji';
  import { transfers } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';

  interface Gif {
    file: FileInfo;
    favorite: boolean;
  }

  let {
    query,
    onpick,
  }: {
    query: string;
    onpick: (id: string) => void;
  } = $props();

  let gifs = $state<Gif[] | null>(null);
  let failed = $state(false);

  async function load() {
    gifs = await call<Gif[]>('gifs');
    had = gifs.length > 0;
  }
  load().catch(() => (failed = true));

  const needle = $derived(fold(query.trim()));
  const found = $derived(
    (gifs ?? []).filter((g) => !needle || fold(g.file.name).includes(needle)),
  );
  const favorites = $derived(found.filter((g) => g.favorite));
  const recent = $derived(found.filter((g) => !g.favorite));

  function here(file: FileInfo): boolean {
    return file.ready || transfers[file.id]?.state === 'ready';
  }

  function pick(gif: Gif) {
    if (here(gif.file)) onpick(gif.file.id);
    // Aún no está en este equipo: se pide.
    else void call('download', { id: gif.file.id }).catch(() => {});
  }

  async function toggle(gif: Gif) {
    const on = !gif.favorite;
    // Se marca al momento; si falla, se deshace.
    gif.favorite = on;
    try {
      await call('gifFavorite', { id: gif.file.id, on });
      // Al quitar uno cuyo mensaje ya no existe, desaparece de la lista.
      if (!on) await load();
    } catch (e) {
      gif.favorite = !on;
      app.notify(errorText(e), 'error');
    }
  }

  function label(name: string): string {
    return name.replace(/\.gif$/i, '');
  }
</script>

{#snippet tiles(list: Gif[])}
  <div class="grid">
    {#each list as gif (gif.file.id)}
      {@const name = label(gif.file.name)}
      <div class="tile">
        <button class="gif" onclick={() => pick(gif)} title={name} aria-label={t('Enviar el GIF {name}', { name })}>
          {#if here(gif.file)}
            <img src={fileUrl(gif.file.id) ?? gif.file.thumb} alt="" loading="lazy" draggable="false" />
          {:else if gif.file.thumb}
            <img class="pending" src={gif.file.thumb} alt="" draggable="false" />
            <span class="get"><Icon name="download" size={18} /></span>
          {:else}
            <span class="get"><Icon name="download" size={18} /></span>
          {/if}
        </button>
        <button
          class="star"
          class:on={gif.favorite}
          onclick={() => toggle(gif)}
          title={gif.favorite ? t('Quitar de favoritos') : t('Guardar en favoritos')}
          aria-label="{gif.favorite ? t('Quitar de favoritos') : t('Guardar en favoritos')}: {name}"
          aria-pressed={gif.favorite}
        >
          <Icon name="star" size={14} />
        </button>
      </div>
    {/each}
  </div>
{/snippet}

{#if failed && !gifs}
  <p class="state">{t('No se pudieron cargar los GIFs.')}</p>
{:else if !gifs}
  <Skeleton shape={had ? 'gifs' : had === false ? 'blank' : 'pane'} />
{:else if gifs.length === 0}
  <p class="state">
    {t(
      'Aquí aparecen los GIFs que envías o recibes en tus chats. Marca con la estrella los que quieras tener siempre a mano.',
    )}
  </p>
{:else if found.length === 0}
  <p class="state">{t('Ningún GIF coincide con «{query}».', { query: query.trim() })}</p>
{:else}
  <div class="scroll">
    {#if favorites.length > 0}
      <section>
        <h3>{t('Favoritos')}</h3>
        {@render tiles(favorites)}
      </section>
    {/if}
    {#if recent.length > 0}
      <section>
        <h3>{t('De tus chats')}</h3>
        {@render tiles(recent)}
      </section>
    {/if}
  </div>
{/if}

<style>
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 var(--s-2) var(--s-2);
  }
  h3 {
    position: sticky;
    top: 0;
    z-index: 2;
    margin: 0;
    padding: var(--s-2) var(--s-1) var(--s-1);
    background: var(--raised);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: var(--s-1);
  }
  .tile {
    position: relative;
  }
  .gif {
    position: relative;
    display: block;
    width: 100%;
    height: 104px;
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--n-3);
    outline: 2px solid transparent;
    outline-offset: -2px;
    transition: outline-color var(--fast);
  }
  .gif:hover,
  .gif:focus-visible {
    outline-color: var(--n-7);
  }
  .gif img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .gif img.pending {
    opacity: 0.5;
  }
  .get {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--n-8);
  }
  .star {
    position: absolute;
    top: var(--s-1);
    right: var(--s-1);
    width: 26px;
    height: 26px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    background: var(--veil);
    color: var(--n-8);
    opacity: 0;
    transition: opacity var(--fast);
  }
  .tile:hover .star,
  .star:focus-visible,
  .star.on {
    opacity: 1;
  }
  .star.on {
    color: var(--warning);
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
