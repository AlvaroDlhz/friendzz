<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // En tableta, los botones que abren las barras guardadas. Van sobre la
  // cabecera, que les deja sitio en `tablet.css`.
  import { onDestroy, tick, untrack } from 'svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import { tablet, type Side } from '../lib/tablet.svelte';
  import Icon from './Icon.svelte';

  const buttons: Record<Side, HTMLButtonElement | undefined> = $state({ left: undefined, right: undefined });

  // El tablero pide toda la pantalla: ahí las barras se guardan siempre.
  $effect(() => {
    tablet.roomy = !!app.chatKey && app.tab === 'board';
  });

  // Al elegir a dónde ir, o al abrir un cuadro, la barra ya ha cumplido.
  $effect(() => {
    void [app.chatKey, app.view.kind, app.tab, app.dialog, tablet.layout];
    untrack(() => (tablet.drawer = null));
  });

  // A media pantalla las pestañas se deslizan: la abierta, siempre a la vista.
  $effect(() => {
    void [app.tab, app.chatKey, tablet.width];
    void tick().then(() =>
      document
        .querySelector('.chat > header > .tabs [aria-selected="true"]')
        ?.scrollIntoView({ block: 'nearest', inline: 'nearest' }),
    );
  });

  // El foco entra en la barra al abrirla y vuelve a su botón al cerrarla.
  let last: Side | null = null;
  $effect(() => {
    const now = tablet.drawer;
    // Con una barra abierta, el tabulador no sale a lo que queda detrás.
    const open = now && (now === 'left' ? '.rail' : '.sidebar');
    for (const el of document.querySelectorAll<HTMLElement>('.shell > :not(.scrim)')) {
      el.inert = !!open && !el.matches(open);
    }
    if (now) {
      void tick().then(() =>
        document.querySelector<HTMLElement>(now === 'left' ? '.rail button' : '.sidebar button')?.focus({ preventScroll: true }),
      );
    } else if (last && !app.dialog && document.activeElement?.closest('.rail, .sidebar')) {
      buttons[last]?.focus({ preventScroll: true });
    }
    last = now;
  });
  // Al volver a escritorio con una abierta, nada se queda bloqueado.
  onDestroy(() => {
    for (const el of document.querySelectorAll<HTMLElement>('.shell > [inert]')) el.inert = false;
  });

  // Con la barra de canales guardada, colgar y silenciar siguen a mano.
  const call = $derived(app.voice.current);
  const quiet = $derived(!!call && (call.muted || call.deafened));
  $effect(() => {
    tablet.call = !!call;
  });
  const act = (action: Promise<void>) => action.catch((e) => app.notify(errorText(e), 'error'));

  const inServer = $derived(app.view.kind === 'server' ? app.view.server : null);
  const elsewhere = $derived(
    app.servers.reduce((sum, s) => sum + (s.id === inServer ? 0 : app.serverUnread(s.id)), inServer ? app.dmUnread : 0),
  );
  const nearby = $derived(inServer ? app.serverUnread(inServer) : app.dmUnread);

  const toggle = (side: Side) => (tablet.drawer = tablet.drawer === side ? null : side);

  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !tablet.drawer || app.dialog || document.querySelector('[role="menu"]')) return;
    e.preventDefault();
    e.stopPropagation();
    tablet.drawer = null;
  }
</script>

<svelte:window onkeydowncapture={onKey} />

{#snippet opener(side: Side, label: string, unread: number)}
  <button
    class="opener {side}"
    bind:this={buttons[side]}
    onclick={() => toggle(side)}
    aria-label={label}
    aria-expanded={tablet.drawer === side}
  >
    <Icon name="sidebar" size={22} />
    {#if unread > 0}<span class="dot"></span>{/if}
  </button>
{/snippet}

{@render opener('left', t('Servidores'), tablet.layout === 'drawers' ? elsewhere : 0)}
{#if tablet.layout === 'drawers'}
  {@render opener('right', inServer ? t('Canales') : t('Mensajes directos'), nearby)}
{/if}
{#if call && tablet.layout === 'drawers'}
  <div class="call" role="group" aria-label={t('Voz conectada')}>
    <span class="where" class:warn={!!call.error}>
      {call.error ? t('Voz con problemas') : (app.voiceLabel?.channel ?? t('Canal de voz'))}
    </span>
    <button
      class:off={quiet}
      onclick={() => act(app.setVoice({ muted: !quiet }))}
      aria-pressed={quiet}
      title={quiet ? t('Activar micrófono') : t('Silenciar micrófono')}
      aria-label={quiet ? t('Activar micrófono') : t('Silenciar micrófono')}
    >
      <Icon name={quiet ? 'micOff' : 'mic'} size={20} />
    </button>
    <button
      class:off={call.deafened}
      onclick={() => act(app.setVoice({ deafened: !call.deafened }))}
      aria-pressed={call.deafened}
      title={call.deafened ? t('Volver a oír') : t('Dejar de oír')}
      aria-label={call.deafened ? t('Volver a oír') : t('Dejar de oír')}
    >
      <Icon name={call.deafened ? 'headphonesOff' : 'headphones'} size={20} />
    </button>
    <button
      class:on={call.video}
      onclick={() => act(app.setVideo(!call.video))}
      aria-pressed={call.video}
      title={call.video ? t('Apagar la cámara') : t('Encender la cámara')}
      aria-label={call.video ? t('Apagar la cámara') : t('Encender la cámara')}
    >
      <Icon name={call.video ? 'video' : 'videoOff'} size={20} />
    </button>
    <button
      class="leave"
      onclick={() => act(app.leaveVoice())}
      title={t('Salir del canal de voz')}
      aria-label={t('Salir del canal de voz')}
    >
      <Icon name="hangUp" size={20} />
    </button>
  </div>
{/if}
{#if tablet.drawer}
  <button class="scrim" tabindex="-1" aria-label={t('Cerrar')} onclick={() => (tablet.drawer = null)}></button>
{/if}

<style>
  .opener {
    position: absolute;
    z-index: 6;
    top: 0;
    display: grid;
    place-items: center;
    width: var(--touch);
    height: var(--top-h);
    border-radius: var(--r-sm);
    color: var(--n-7);
  }
  .opener:active {
    color: var(--n-8);
    background: var(--n-3);
  }
  .left {
    left: calc(var(--dock) + var(--s-1));
  }
  .right {
    right: var(--s-1);
  }
  .right :global(svg) {
    transform: scaleX(-1);
  }
  .dot {
    position: absolute;
    top: 14px;
    right: 8px;
    width: 10px;
    height: 10px;
    border: 2px solid var(--canvas);
    border-radius: var(--r-full);
    background: var(--accent);
  }
  .call {
    position: absolute;
    z-index: 5;
    top: 0;
    left: calc(var(--touch) + var(--s-2));
    right: calc(var(--touch) + var(--s-2));
    height: var(--top-h);
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-1);
  }
  .where {
    min-width: 0;
    margin-right: var(--s-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--success);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
  }
  .where.warn {
    color: var(--warning);
  }
  .call button {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--touch);
    height: var(--touch);
    border-radius: var(--r-sm);
    color: var(--n-7);
  }
  .call button:active {
    background: var(--n-3);
  }
  .call .off,
  .call .leave {
    color: var(--danger);
  }
  .call .on {
    color: var(--accent);
  }
  .scrim {
    position: absolute;
    z-index: 7;
    inset: 0;
    background: var(--scrim);
    animation: fade-in var(--enter);
  }
</style>
