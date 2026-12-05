<script lang="ts">
  import { app } from '../lib/state.svelte';
  import { initial } from '../lib/format';
  import Icon from './Icon.svelte';
</script>

<nav class="rail" aria-label="Servidores">
  <button
    class="item"
    class:active={app.view.kind !== 'server'}
    onclick={() => app.openHome()}
    title="Mensajes directos"
    aria-label="Mensajes directos"
  >
    <Icon name="message" size={22} />
    {#if app.dmUnread > 0 && app.view.kind === 'server'}
      <span class="badge">{app.dmUnread > 99 ? '99+' : app.dmUnread}</span>
    {/if}
  </button>

  <span class="rule"></span>

  <div class="list">
    {#each app.servers as server (server.id)}
      {@const unread = app.serverUnread(server.id)}
      <button
        class="item server"
        class:active={app.view.kind === 'server' && app.view.server === server.id}
        onclick={() => app.openServer(server.id)}
        title={server.name}
        aria-label={server.name}
      >
        {#if server.icon && app.images[server.icon]}
          <img src={app.images[server.icon]} alt="" draggable="false" />
        {:else}
          {initial(server.name)}
        {/if}
        {#if unread > 0}
          <span class="badge">{unread > 99 ? '99+' : unread}</span>
        {/if}
      </button>
    {/each}

    <button
      class="item add"
      onclick={() => (app.dialog = 'server')}
      title="Crear un servidor o unirte a uno"
      aria-label="Crear un servidor o unirte a uno"
    >
      <Icon name="plus" size={22} />
    </button>
  </div>

  <!-- Alineado con la franja del perfil de la barra lateral. -->
  <div class="bottom">
    <button
      class="settings"
      onclick={() => (app.dialog = 'settings')}
      title="Ajustes"
      aria-label="Ajustes"
    >
      <Icon name="settings" size={20} />
    </button>
  </div>
</nav>

<style>
  .rail {
    width: 64px;
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-3) 0 0;
    background: var(--n-0);
  }
  .bottom {
    flex: none;
    display: grid;
    place-items: center;
    width: 100%;
    height: 64px;
  }
  .settings {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .settings:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .list {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    overflow-y: auto;
    flex: 1;
    min-height: 0;
    width: 100%;
    padding-bottom: var(--s-2);
    scrollbar-width: none;
  }
  .rule {
    width: 28px;
    height: 1px;
    background: var(--n-4);
  }
  .item {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: var(--r-md);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-md);
    font-weight: 700;
    transition:
      background var(--fast),
      color var(--fast),
      border-radius var(--fast);
  }
  .item:hover {
    background: var(--n-4);
    color: var(--n-8);
  }
  .item.active {
    background: var(--accent);
    color: var(--on-accent);
  }
  .item img {
    width: 100%;
    height: 100%;
    border-radius: inherit;
    object-fit: cover;
  }
  /* Con icono no hay fondo que colorear: el servidor abierto lleva un aro. */
  .item.active:has(img) {
    box-shadow:
      0 0 0 2px var(--n-0),
      0 0 0 4px var(--accent);
  }
  .item.add {
    background: transparent;
    border: 1px dashed var(--n-5);
    color: var(--n-6);
  }
  .item.add:hover {
    border-color: var(--accent);
    color: var(--accent);
    background: var(--accent-soft);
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
