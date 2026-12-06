<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { app } from '../lib/state.svelte';
  import { fold } from '../lib/emoji';
  import { initial } from '../lib/format';
  import Icon from './Icon.svelte';

  // Lo que se vería como aviso en la barra si estuviera a la vista.
  const unread = $derived(
    (app.dmUnread > 0 && app.view.kind === 'server') ||
      app.servers.some((s) => app.serverUnread(s.id) > 0),
  );

  /** Lo escrito en el buscador de servidores. */
  let query = $state('');
  const needle = $derived(fold(query.trim()));
  const shown = $derived(
    needle ? app.servers.filter((s) => fold(s.name).includes(needle)) : app.servers,
  );

  function open(id: string) {
    app.openServer(id);
    query = '';
    // Sin el foco dentro, la barra se vuelve a esconder.
    (document.activeElement as HTMLElement | null)?.blur();
  }

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && needle && shown[0]) {
      e.preventDefault();
      open(shown[0].id);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      if (query) query = '';
      else (e.currentTarget as HTMLElement).blur();
    }
  }
</script>

<!-- La barra vive escondida tras esta franja y sale al pasar el ratón por ella
     (o al entrar con el teclado), por encima del resto sin mover nada. -->
<div class="edge" class:unread>
  <span class="grip" aria-hidden="true"></span>
<nav class="rail" aria-label={t('Servidores')}>
  <button class="row" class:active={app.view.kind !== 'server'} onclick={() => app.openHome()}>
    <span class="item">
      <Icon name="message" size={22} />
      {#if app.dmUnread > 0 && app.view.kind === 'server'}
        <span class="badge">{app.dmUnread > 99 ? '99+' : app.dmUnread}</span>
      {/if}
    </span>
    <span class="name">{t('Mensajes directos')}</span>
  </button>

  <span class="rule"></span>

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
        onclick={() => open(server.id)}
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

  <!-- Alineado con la franja del perfil de la barra lateral. -->
  <div class="bottom">
    <button class="row quiet" onclick={() => (app.dialog = 'settings')}>
      <span class="item plain"><Icon name="settings" size={20} /></span>
      <span class="name">{t('Ajustes')}</span>
    </button>
  </div>
</nav>
</div>

<style>
  .edge {
    position: relative;
    flex: none;
    width: 12px;
    display: grid;
    place-items: center;
    background: var(--n-0);
    z-index: 5;
  }
  .grip {
    width: 4px;
    height: 40px;
    border-radius: var(--r-full);
    background: var(--n-4);
    transition:
      background var(--fast),
      opacity var(--fast);
  }
  .edge.unread .grip {
    background: var(--accent);
  }
  .edge:hover .grip,
  .edge:has(:focus-visible) .grip {
    opacity: 0;
  }
  .rail {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: 248px;
    transform: translateX(-100%);
    visibility: hidden;
    /* Al salir espera un momento antes de esconderse, para no perderla por
       un movimiento torpe del ratón. */
    opacity: 0;
    /* Capa propia: el panel y su sombra se mueven sin repintarse. */
    will-change: transform, opacity;
    transition:
      transform 140ms cubic-bezier(0.4, 0, 1, 1) 120ms,
      opacity 140ms linear 120ms,
      visibility 0s linear 260ms;
    box-shadow: var(--shadow-pop);
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-2) var(--s-2) 0;
    background: var(--n-0);
  }
  .edge:hover .rail,
  .edge:has(:focus-visible) .rail {
    transform: none;
    visibility: visible;
    opacity: 1;
    transition:
      transform 130ms cubic-bezier(0.16, 1, 0.3, 1),
      opacity 80ms linear,
      visibility 0s;
  }
  @media (prefers-reduced-motion: reduce) {
    .rail {
      transition-duration: 0s;
    }
  }
  .bottom {
    flex: none;
    display: flex;
    align-items: center;
    height: 64px;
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
  .search {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 36px;
    padding: 0 var(--s-2) 0 var(--s-3);
    background: var(--n-1);
    border: 1px solid var(--n-3);
    border-radius: var(--r-md);
    color: var(--n-6);
    cursor: text;
  }
  .search:focus-within {
    border-color: var(--n-5);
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
  .rule {
    flex: none;
    height: 1px;
    margin: 0 var(--s-2);
    background: var(--n-4);
  }
  .row {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    width: 100%;
    padding: 6px;
    border-radius: var(--r-md);
    color: var(--n-7);
    text-align: left;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .row:hover {
    background: var(--n-2);
    color: var(--n-8);
  }
  .row.active {
    background: var(--n-3);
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
    font-weight: 600;
  }
  .item {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: var(--r-md);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-md);
    font-weight: 700;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .row:hover .item {
    background: var(--n-4);
  }
  .row.active .item {
    background: var(--accent);
    color: var(--on-accent);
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
    border-color: var(--accent);
    color: var(--accent);
  }
  .item.plain,
  .row:hover .item.plain {
    background: transparent;
    color: inherit;
  }
  .badge {
    position: absolute;
    right: -4px;
    bottom: -4px;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    display: grid;
    place-items: center;
    border-radius: var(--r-full);
    background: var(--danger);
    color: #1d0b0c;
    font-size: 11px;
    font-weight: 700;
    border: 2px solid var(--n-0);
    box-sizing: content-box;
  }
</style>
