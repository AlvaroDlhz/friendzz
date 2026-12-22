<script lang="ts">
  import { i18n, t } from './lib/i18n.svelte';
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { app } from './lib/state.svelte';
  import CallVideo from './components/CallVideo.svelte';
  import Chat from './components/Chat.svelte';
  import Dialogs from './components/Dialogs.svelte';
  import Home from './components/Home.svelte';
  import HomeScreenBanner from './components/HomeScreenBanner.svelte';
  import HomeScreenIntro from './components/HomeScreenIntro.svelte';
  import Landing from './components/Landing.svelte';
  import Onboarding from './components/Onboarding.svelte';
  import Rail from './components/Rail.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import PhoneBars from './components/PhoneBars.svelte';
  import PhoneStrip from './components/PhoneStrip.svelte';
  import TabletBars from './components/TabletBars.svelte';
  import TabletHint from './components/TabletHint.svelte';
  import Titlebar from './components/Titlebar.svelte';
  import UpdateBanner from './components/UpdateBanner.svelte';
  import AccountBanner from './components/AccountBanner.svelte';
  import AccountDialogs from './components/AccountDialogs.svelte';
  import DeviceRemoved from './components/DeviceRemoved.svelte';
  import JoinAccount from './components/JoinAccount.svelte';
  import { account } from './lib/account.svelte';
  import { READY } from './lib/ready';
  import { phoneFailed } from './lib/phone.svelte';
  import { tablet } from './lib/tablet.svelte';
  import { updates } from './lib/update.svelte';
  import { inTauri, inWeb } from './lib/api';
  import { about, appleWebKit } from './lib/device';
  import { failDetail } from './lib/web/client';
  import { dataAtRisk } from './lib/homeScreen';
  import { forced, hasProfile, preloadEngine, rememberProfile } from './lib/landing';
  import { callVideo } from './lib/video.svelte';
  import Skeleton from './components/Skeleton.svelte';
  import { spell } from './lib/spell.svelte';
  import { enters } from './lib/entrance';

  // El documento dice en qué idioma está, para lectores de pantalla y guiones.
  $effect(() => {
    document.documentElement.lang = i18n.locale;
  });

  // Alojando algún servidor, cerrar la ventana no apaga la app: se queda
  // en la bandeja del sistema, con su menú en mi idioma.
  const hosting = $derived(
    app.servers.some((s) => s.host?.mine) || app.hiddenServers.some((s) => s.hostedHere),
  );
  $effect(() => {
    if (!inTauri) return;
    void invoke('keep_running', {
      on: hosting,
      open: t('Abrir friendzz'),
      quit: t('Salir de friendzz'),
      tip: t('friendzz sigue en marcha: este equipo aloja un servidor'),
    }).catch(() => {});
  });

  // El corrector sigue a sus ajustes y, sin idiomas elegidos, al de la app.
  $effect(() => spell.apply());

  // También cuenta mi pantalla: no me la veo, pero se avisa de que va.
  const hasVideo = $derived(
    callVideo.peers.length > 0 || callVideo.screens.length > 0 || !!app.voice.current?.screen,
  );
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

  /**
   * Qué se ve al abrir: mientras se mira si hay perfil, nada (son
   * milisegundos); la portada, a quien no lo tiene; si no, la app. En iPad
   * y iPhone, entre la portada y la app, el consejo de instalarla.
   */
  let stage = $state<'checking' | 'landing' | 'homeScreen' | 'app'>('checking');

  /** Fuera de la computadora, si el motor tarda mucho se dice en qué aparato. */
  let slow = $state(false);

  /**
   * Los móviles que no se actualizan no saben guardar los datos. El motor lo
   * achaca a una pestaña privada; ahí la función existe, aunque se niegue.
   */
  const canStore = typeof navigator.storage?.getDirectory === 'function';

  /** Arranca el motor y la app. */
  function start() {
    stage = 'app';
    if (about()) setTimeout(() => (slow = true), 20_000);
    void app.init();
    callVideo.start();
    void updates.init();
    void spell.init();
  }

  /** Al salir de la portada. En un iPad o iPhone, antes de arrancar se mira si conviene instalarla. */
  let entering = false;
  function enter() {
    if (!appleWebKit) return start();
    if (entering) return;
    entering = true;
    void (async () => {
      if (!(await hasProfile()) && dataAtRisk()) stage = 'homeScreen';
      else start();
    })();
  }

  // Con un perfil con nombre, la próxima vez no hay portada.
  $effect(() => {
    if (app.me?.name) rememberProfile();
  });

  onMount(() => {
    // La portada es de la web; el escritorio y el modo `?api` van directos.
    if (!inWeb) return start();
    void (forced ? Promise.resolve(false) : hasProfile()).then((found) => {
      if (found) return start();
      stage = 'landing';
      preloadEngine();
    });
  });
</script>

<svelte:window ondragover={swallowDrop} ondrop={swallowDrop} />

<div class="frame">
  {#if inTauri}<Titlebar />{/if}
  {#if app.ready}<UpdateBanner />{/if}
  {#if READY.devices && app.ready && app.me?.name && !account.joining}<AccountBanner />{/if}
  {#if appleWebKit && app.ready && app.me?.name}<HomeScreenBanner />{/if}
  {#if tablet.phone && app.ready && app.me?.name}
    <svelte:boundary onerror={phoneFailed}><PhoneStrip /></svelte:boundary>
  {/if}
  <div class="content">
    {#if stage === 'checking'}
      <main class="center"></main>
    {:else if stage === 'landing'}
      <Landing onenter={enter} />
    {:else if stage === 'homeScreen'}
      <HomeScreenIntro oncontinue={start} />
    {:else if app.fatal}
      <main class="center">
        <h1>{t('No se pudo iniciar friendzz')}</h1>
        <p class="hint">
          {#if tablet.phone && !canStore}
            {t('Este navegador es antiguo y no puede guardar tus datos. Actualízalo y vuelve a entrar.')}
          {:else}
            {app.fatal}
          {/if}
        </p>
        {#if about()}<p class="hint about">{[about(), failDetail].filter(Boolean).join(' · ')}</p>{/if}
        <button class="btn quiet" onclick={() => location.reload()}>{t('Reintentar')}</button>
      </main>
    {:else if !app.ready}
      <main class="center">
        <span class="spinner"></span>
        {#if slow}
          <p class="hint">{t('Está tardando más de lo normal. Si no avanza, haz una captura de esta pantalla.')}</p>
          <p class="hint about">{about()}</p>
        {/if}
      </main>
    {:else if READY.devices && account.removedHere}
      <DeviceRemoved />
    {:else if READY.devices && account.joining}
      <JoinAccount />
    {:else if !app.me?.name}
      <Onboarding />
    {:else}
      <div class="shell" use:enters>
        <Rail />
        {#if tablet.phone}
          <svelte:boundary onerror={phoneFailed}><PhoneBars /></svelte:boundary>
        {:else if tablet.on}
          <TabletBars />
        {/if}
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
          <!-- En teléfono se ve la lista de canales: solo al entrar en uno. -->
          {#if !tablet.phone || app.entering}<Skeleton shape="chat" />{/if}
        {:else}
          <Home />
        {/if}
        <Sidebar />
      </div>
      <Dialogs />
      {#if READY.devices}<AccountDialogs />{/if}
    {/if}
  </div>
</div>

{#if tablet.on}<TabletHint />{/if}

{#if app.toast}
  {@const toast = app.toast}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="toast"
    class:bad={toast.kind === 'error'}
    class:acts={toast.action}
    role="status"
    onmouseenter={() => app.holdToast(true)}
    onmouseleave={() => app.holdToast(false)}
    onfocusin={() => app.holdToast(true)}
    onfocusout={() => app.holdToast(false)}
  >
    <span>{toast.text}</span>
    {#if toast.action}
      <button
        onclick={() => {
          // Antes de cerrarlo: al cerrarse, su acción ya no está.
          const run = toast.action?.run;
          app.toast = null;
          run?.();
        }}
      >
        {toast.action.label}
      </button>
    {/if}
  </div>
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
  .center .about {
    overflow-wrap: anywhere;
    user-select: text;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: var(--s-5);
    transform: translateX(-50%);
    max-width: min(480px, calc(100vw - 32px));
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-md);
    background: var(--primary);
    color: var(--on-primary);
    font-weight: var(--w-medium);
    box-shadow: var(--shadow-pop);
    z-index: 10;
    animation: toast-in var(--enter);
  }
  /* Conserva el centrado, que también va en `transform`. */
  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translate(-50%, 8px);
    }
  }
  .toast.acts {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-2) var(--s-2) var(--s-4);
  }
  .toast span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .toast button {
    flex: none;
    height: var(--control);
    padding: 0 var(--s-3);
    border: 1px solid currentColor;
    border-radius: var(--r-sm);
    font-weight: var(--w-strong);
  }
  .toast button:hover {
    background: var(--on-primary);
    border-color: var(--on-primary);
    color: var(--primary);
  }
  .toast button:focus-visible {
    outline: 2px solid currentColor;
    outline-offset: 2px;
  }
  .toast.bad {
    background: var(--danger);
    color: var(--on-danger);
  }
</style>
