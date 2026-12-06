<script lang="ts">
  import { i18n, t } from './lib/i18n.svelte';
  import { onMount } from 'svelte';
  import { app } from './lib/state.svelte';
  import CallVideo from './components/CallVideo.svelte';
  import Chat from './components/Chat.svelte';
  import Dialogs from './components/Dialogs.svelte';
  import Icon from './components/Icon.svelte';
  import Onboarding from './components/Onboarding.svelte';
  import Rail from './components/Rail.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import Titlebar from './components/Titlebar.svelte';
  import UpdateBanner from './components/UpdateBanner.svelte';
  import { updates } from './lib/update.svelte';
  import { inTauri } from './lib/api';
  import { callVideo } from './lib/video.svelte';

  // El documento dice en qué idioma está, para lectores de pantalla y guiones.
  $effect(() => {
    document.documentElement.lang = i18n.locale;
  });

  const hasVideo = $derived(callVideo.peers.length > 0);
  let videoExpanded = $state(false);

  /**
   * Un archivo soltado donde nadie lo espera haría que la ventana lo
   * abriera en lugar de la app, sin forma de volver. Aquí se evita siempre;
   * quien sí quiere el archivo (el chat) lo recoge antes.
   */
  function swallowDrop(e: DragEvent) {
    const el = e.target as HTMLElement | null;
    const field = el?.tagName === 'INPUT' || el?.tagName === 'TEXTAREA';
    const types = Array.from(e.dataTransfer?.types ?? []);
    const files = types.includes('Files') || types.includes('text/uri-list');
    // Arrastrar texto a un cuadro de texto sigue funcionando.
    if (field && !files) return;
    e.preventDefault();
  }

  onMount(() => {
    void app.init();
    callVideo.start();
    void updates.init();
  });
</script>

<svelte:window ondragover={swallowDrop} ondrop={swallowDrop} />

<div class="frame">
  {#if inTauri}<Titlebar />{/if}
  {#if app.ready}<UpdateBanner />{/if}
  <div class="content">
    {#if app.fatal}
      <main class="center">
        <h1>{t('No se pudo iniciar friendzz')}</h1>
        <p class="hint">{app.fatal}</p>
        <button class="btn quiet" onclick={() => location.reload()}>{t('Reintentar')}</button>
      </main>
    {:else if !app.ready}
      <main class="center"><span class="spinner"></span></main>
    {:else if !app.me?.name}
      <Onboarding />
    {:else}
      <div class="shell">
        <Rail />
        {#if hasVideo}
          <div class="with-video">
            {#if app.chatKey}
              <CallVideo bind:expanded={videoExpanded} />
              {#if !videoExpanded}<Chat />{/if}
            {:else}
              <CallVideo alone />
            {/if}
          </div>
        {:else if app.chatKey}
          <Chat />
        {:else if app.view.kind === 'server'}
          <main class="center"><span class="spinner"></span></main>
        {:else}
          <main class="center welcome">
            <h1>{t('Hola, {name}', { name: app.me.name })}</h1>
            <p class="hint">
              {t(
                'Aquí no hay servidor central: los mensajes van directamente entre los equipos de quienes hablan. Elige por dónde empezar.',
              )}
            </p>
            <div class="actions">
              <button class="btn primary" onclick={() => (app.dialog = 'contact')}>
                <Icon name="userPlus" size={16} /> {t('Añadir un contacto')}
              </button>
              <button class="btn quiet" onclick={() => (app.dialog = 'server')}>
                <Icon name="users" size={16} /> {t('Crear o unirme a un servidor')}
              </button>
            </div>
          </main>
        {/if}
        <Sidebar />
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
  .with-video {
    flex: 1;
    min-width: 0;
    min-height: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  /* El chat se queda con el alto que sobra bajo el vídeo, sin empujar. */
  .with-video > :global(.chat) {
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
