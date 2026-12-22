<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { app } from '../lib/state.svelte';
  import { fold } from '../lib/emoji';
  import { initial } from '../lib/format';
  import type { Server } from '../lib/api';
  import { READY } from '../lib/ready';
  import { tablet } from '../lib/tablet.svelte';
  import ComposerMenu, { type ComposerOption } from './ComposerMenu.svelte';
  import Icon from './Icon.svelte';
  import SponsorHeart from './SponsorHeart.svelte';

  const SPONSOR = 'https://github.com/sponsors/AlvaroDlhz';

  /** Lo escrito en el buscador de servidores. */
  let query = $state('');
  const needle = $derived(fold(query.trim()));
  const shown = $derived(
    needle ? app.servers.filter((s) => fold(s.name).includes(needle)) : app.servers,
  );

  function open(id: string) {
    app.openServer(id);
    query = '';
  }

  /** El menú de un servidor: clic derecho, la tecla de menú o Mayús+F10. */
  let menu = $state<{ server: Server; anchor: HTMLElement; at: { x: number; y: number } } | null>(null);

  function openMenu(e: MouseEvent & { currentTarget: HTMLElement }, server: Server) {
    if (!READY.hideServers) return;
    e.preventDefault();
    const anchor = e.currentTarget;
    const box = anchor.getBoundingClientRect();
    // Con el teclado no hay cursor: sale junto al servidor.
    const at = e.button === 2 ? { x: e.clientX, y: e.clientY } : { x: box.left + 24, y: box.bottom };
    menu = { server, anchor, at };
  }
  const options = $derived<ComposerOption[]>([
    {
      id: 'settings',
      icon: 'settings',
      label: t('Ajustes del servidor'),
      hint: t('Avisos, miembros e invitaciones'),
    },
    {
      id: 'hide',
      icon: 'eyeOff',
      label: t('Quitar de mi lista'),
      hint: t('Deja de verse aquí, sin salir de él'),
    },
  ]);
  function pick(option: ComposerOption, server: Server, anchor: HTMLElement) {
    // Así, al cancelar, el foco vuelve al servidor.
    anchor.focus();
    if (option.id === 'hide') return app.askHide(server);
    void app.openServer(server.id);
    app.serverSection = 'general';
    app.dialog = 'serverSettings';
  }

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && needle && shown[0]) {
      e.preventDefault();
      open(shown[0].id);
    } else if (e.key === 'Escape' && query) {
      e.preventDefault();
      query = '';
    }
  }
</script>

<nav class="rail" aria-label={t('Servidores')}>
  {#if tablet.phone}<h1 class="phone-title">{t('Servidores')}</h1>{/if}
  <div class="top">
    <button class="row" class:active={app.view.kind !== 'server'} onclick={() => app.openHome()}>
      <span class="item plain">
        <Icon name="home" size={20} />
        {#if app.dmUnread > 0 && app.view.kind === 'server'}
          <span class="badge">{app.dmUnread > 99 ? '99+' : app.dmUnread}</span>
        {/if}
      </span>
      <span class="name">{t('Inicio')}</span>
    </button>
  </div>

  {#if app.servers.length > 0}
    <label class="search">
      <Icon name="search" size={16} />
      <input
        type="text"
        bind:value={query}
        placeholder={t('Buscar servidor')}
        aria-label={t('Buscar servidor')}
        spellcheck="false"
        autocomplete="off"
        onkeydown={onSearchKey}
      />
      {#if query}
        <button onclick={() => (query = '')} title={t('Borrar')} aria-label={t('Borrar búsqueda')}>
          <Icon name="x" size={14} />
        </button>
      {/if}
    </label>
  {/if}

  <div class="list">
    {#if needle && shown.length === 0}
      <p class="none">{t('Ningún servidor se llama así.')}</p>
    {/if}
    {#each shown as server (server.id)}
      {@const count = app.serverUnread(server.id)}
      <button
        class="row"
        class:active={app.view.kind === 'server' && app.view.server === server.id}
        class:menued={menu?.server.id === server.id}
        onclick={() => open(server.id)}
        oncontextmenu={(e) => openMenu(e, server)}
        title={server.name}
      >
        <span class="item server">
          {#if server.icon && app.images[server.icon]}
            <img src={app.images[server.icon]} alt="" draggable="false" />
          {:else}
            {initial(server.name)}
          {/if}
          {#if count > 0}
            <span class="badge">{count > 99 ? '99+' : count}</span>
          {/if}
        </span>
        <span class="name">{server.name}</span>
      </button>
    {/each}

    {#if !needle}
      <button class="row quiet" onclick={() => (app.dialog = 'server')}>
        <span class="item add"><Icon name="plus" size={22} /></span>
        <span class="name">{t('Añadir servidor')}</span>
      </button>
    {/if}
  </div>

  <!-- «Sponsor» se queda en inglés, como en GitHub; la explicación va traducida. -->
  <a
    class="row quiet sponsor"
    href={SPONSOR}
    target="_blank"
    rel="noopener noreferrer"
    title={t('Apoyar friendzz en GitHub Sponsors')}
    aria-label="Sponsor: {t('Apoyar friendzz en GitHub Sponsors')} {t('(se abre en una pestaña nueva)')}"
  >
    <span class="item plain"><SponsorHeart size={20} /></span>
    <span class="name">Sponsor</span>
  </a>

  <!-- Alineado con la franja del perfil de la barra lateral. -->
  <div class="bottom">
    <button class="row quiet" onclick={() => (app.dialog = 'settings')}>
      <span class="item plain"><Icon name="settings" size={20} /></span>
      <span class="name">{t('Ajustes')}</span>
    </button>
  </div>
</nav>

{#if menu}
  {@const { server, anchor, at } = menu}
  {#key at}
    <ComposerMenu
      title={server.name}
      {options}
      {anchor}
      {at}
      onpick={(option) => pick(option, server, anchor)}
      onclose={() => (menu = null)}
    />
  {/key}
{/if}

<style>
  .rail {
    flex: none;
    width: var(--rail-w);
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: 0 var(--s-2);
    background: var(--panel);
    border-right: 1px solid var(--line);
  }
  /* Alineada con las cabeceras del chat y de la barra lateral; la línea llega
     a los dos bordes de la columna. */
  .top {
    flex: none;
    display: flex;
    align-items: center;
    height: var(--top-h);
    margin: 0 calc(-1 * var(--s-2));
    padding: 0 var(--s-2);
    border-bottom: 1px solid var(--line);
  }
  .top .row {
    height: var(--control);
    padding-block: 0;
  }
  .top .item {
    height: 28px;
  }
  .bottom {
    flex: none;
    display: flex;
    align-items: center;
    height: 64px;
  }
  /* Pegado a «Ajustes», que ya trae aire dentro de su franja. */
  .sponsor {
    margin-bottom: calc(-1 * var(--s-2));
    text-decoration: none;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
    padding-bottom: var(--s-2);
    scrollbar-width: none;
  }
  /* La lista recorta lo que sale de ella: el marco del foco va por dentro. */
  .list .row:focus-visible {
    outline-offset: -2px;
  }
  .search {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control);
    padding: 0 var(--s-2) 0 var(--s-3);
    background: var(--n-0);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    color: var(--n-6);
    cursor: text;
  }
  .search:focus-within {
    border-color: var(--line-focus);
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  .search input::placeholder {
    color: var(--n-6);
  }
  .search button {
    flex: none;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .search button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .none {
    margin: 0;
    padding: var(--s-3) var(--s-2);
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .row {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    width: 100%;
    padding: 6px;
    border: 1px solid transparent;
    border-radius: var(--r-md);
    color: var(--n-7);
    text-align: left;
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .row:hover,
  .row.menued {
    background: var(--n-2);
    color: var(--n-8);
  }
  .row.active {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .row.quiet {
    color: var(--n-6);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
  }
  .item {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-md);
    font-weight: var(--w-strong);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .row:hover .item {
    background: var(--n-4);
  }
  .row.active .item {
    background: var(--n-4);
    border-color: var(--line-strong);
    color: var(--n-8);
  }
  .item img {
    width: 100%;
    height: 100%;
    border-radius: inherit;
    object-fit: cover;
  }
  .item.add,
  .row:hover .item.add {
    background: transparent;
    border: 1px dashed var(--n-5);
    color: inherit;
  }
  .row:hover .item.add {
    border-color: var(--n-6);
    color: var(--n-8);
  }
  .item.plain,
  .row:hover .item.plain,
  .row.active .item.plain {
    background: transparent;
    border-color: transparent;
    color: inherit;
  }
  .badge {
    position: absolute;
    right: -6px;
    bottom: -6px;
    min-width: 20px;
    height: 20px;
    padding: 0 var(--s-1);
    display: grid;
    place-items: center;
    border-radius: var(--r-full);
    background: var(--accent);
    color: var(--on-accent);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
    border: 2px solid var(--panel);
    box-sizing: border-box;
  }
</style>
