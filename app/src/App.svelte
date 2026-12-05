<script lang="ts">
  import { onMount } from 'svelte';
  import { app } from './lib/state.svelte';
  import Chat from './components/Chat.svelte';
  import Dialogs from './components/Dialogs.svelte';
  import Icon from './components/Icon.svelte';
  import Members from './components/Members.svelte';
  import Onboarding from './components/Onboarding.svelte';
  import Rail from './components/Rail.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import Titlebar from './components/Titlebar.svelte';
  import UpdateBanner from './components/UpdateBanner.svelte';
  import { updates } from './lib/update.svelte';
  import { inTauri } from './lib/api';

  onMount(() => {
    void app.init();
    void updates.init();
  });
</script>

<div class="frame">
  {#if inTauri}<Titlebar />{/if}
  {#if app.ready}<UpdateBanner />{/if}
  <div class="content">
    {#if app.fatal}
      <main class="center">
        <h1>No se pudo iniciar friendzz</h1>
        <p class="hint">{app.fatal}</p>
        <button class="btn quiet" onclick={() => location.reload()}>Reintentar</button>
      </main>
    {:else if !app.ready}
      <main class="center"><span class="spinner"></span></main>
    {:else if !app.me?.name}
      <Onboarding />
    {:else}
      <div class="shell">
        <Rail />
        <Sidebar />
        {#if app.chatKey}
          <Chat />
          {#if app.view.kind === 'server'}<Members />{/if}
        {:else if app.view.kind === 'server'}
          <main class="center"><span class="spinner"></span></main>
        {:else}
          <main class="center welcome">
            <h1>Hola, {app.me.name}</h1>
            <p class="hint">
              Aquí no hay servidor central: los mensajes van directamente entre los equipos de quienes
              hablan. Elige por dónde empezar.
            </p>
            <div class="actions">
              <button class="btn primary" onclick={() => (app.dialog = 'contact')}>
                <Icon name="userPlus" size={16} /> Añadir un contacto
              </button>
              <button class="btn quiet" onclick={() => (app.dialog = 'server')}>
                <Icon name="users" size={16} /> Crear o unirme a un servidor
              </button>
            </div>
          </main>
        {/if}
      </div>
      <Dialogs />
    {/if}
  </div>
</div>

{#if app.toast}
  <div class="toast" class:bad={app.toast.kind === 'error'} role="status">{app.toast.text}</div>
{/if}

<style>
  .frame {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .content {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .content > :global(*) {
    flex: 1;
    min-height: 0;
  }
  .shell {
    height: 100%;
    display: flex;
    min-width: 0;
  }
  .center {
    flex: 1;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--s-3);
    padding: var(--s-6);
    text-align: center;
  }
  .center h1 {
    font-size: var(--t-xl);
  }
  .center .hint {
    max-width: 46ch;
    font-size: var(--t-sm);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--s-3);
    margin-top: var(--s-4);
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: var(--s-5);
    transform: translateX(-50%);
    max-width: min(480px, calc(100vw - 32px));
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-sm);
    background: var(--n-8);
    color: var(--n-0);
    font-weight: 600;
    box-shadow: var(--shadow-pop);
    z-index: 10;
  }
  .toast.bad {
    background: var(--danger);
    color: #1d0b0c;
  }
</style>
