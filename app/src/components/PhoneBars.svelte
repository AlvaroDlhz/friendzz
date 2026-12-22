<script lang="ts">
  // En teléfono: la barra de abajo, para las pantallas principales, y el botón
  // de volver de las demás. Lo demás son las piezas de siempre, de una en una.
  import { onMount, tick } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  import { followLetterSize, phone, startPhone, type Root } from '../lib/phone.svelte';
  import { app } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  onMount(() => {
    const stop = startPhone();
    followLetterSize();
    // El tamaño se cambia en los ajustes del sistema: al volver, se mira.
    const look = () => document.visibilityState === 'visible' && followLetterSize();
    document.addEventListener('visibilitychange', look);
    return () => {
      document.removeEventListener('visibilitychange', look);
      stop();
    };
  });

  // Las pestañas de un chat se deslizan: la abierta, siempre a la vista.
  $effect(() => {
    void [app.tab, app.chatKey, app.artifacts.length];
    void tick().then(() =>
      document
        .querySelector('.chat > header > .tabs [aria-selected="true"]')
        ?.scrollIntoView({ block: 'nearest', inline: 'center' }),
    );
  });

  const inside = $derived(phone.screen === 'chat' || phone.screen === 'channels');
  const servers = $derived(app.servers.reduce((sum, s) => sum + app.serverUnread(s.id), 0));
  const tabs = $derived<{ id: Root; icon: string; label: string; unread: number }[]>([
    { id: 'home', icon: 'home', label: t('Inicio'), unread: 0 },
    { id: 'messages', icon: 'message', label: t('Mensajes'), unread: app.dmUnread },
    { id: 'servers', icon: 'users', label: t('Servidores'), unread: servers },
  ]);
</script>

{#if inside}
  <button class="phone-back" onclick={() => phone.back()} aria-label={t('Volver')}>
    <svg viewBox="0 0 24 24" width="24" height="24" aria-hidden="true" focusable="false"><path d="m15 5-7 7 7 7" /></svg>
  </button>
{:else}
  <nav class="phone-tabs" aria-label={t('Principal')}>
    {#each tabs as tab (tab.id)}
      <button aria-current={phone.root === tab.id ? 'page' : undefined} onclick={() => phone.show(tab.id)}>
        <span class="icon">
          <Icon name={tab.icon} size={22} />
          {#if tab.unread > 0}
            <span class="badge">{tab.unread > 99 ? '99+' : tab.unread}</span>
          {/if}
        </span>
        <span class="label">{tab.label}</span>
      </button>
    {/each}
    <button
      onclick={() => {
        app.settingsList = true;
        app.dialog = 'settings';
      }}
      aria-haspopup="dialog"
    >
      <span class="icon"><Icon name="settings" size={22} /></span>
      <span class="label">{t('Ajustes')}</span>
    </button>
  </nav>
{/if}

<style>
  .phone-back {
    position: absolute;
    z-index: 6;
    top: 0;
    left: 0;
    display: grid;
    place-items: center;
    width: var(--touch);
    height: var(--top-h);
    color: var(--n-7);
  }
  .phone-back:active {
    color: var(--n-8);
  }
  .phone-back svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .phone-tabs {
    order: 1;
    flex: none;
    display: grid;
    /* Partes iguales, salvo que un nombre largo necesite más («Configurações»). */
    grid-template-columns: repeat(4, minmax(max-content, 1fr));
    padding-bottom: var(--safe-b);
    border-top: 1px solid var(--line);
    background: var(--panel);
  }
  .phone-tabs button {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: 0;
    height: var(--tabs-h);
    color: var(--n-6);
    transition: color var(--fast);
  }
  .phone-tabs button:active,
  .phone-tabs button[aria-current] {
    color: var(--n-8);
  }
  .phone-tabs button:focus-visible {
    outline-offset: -2px;
  }
  /* La abierta se distingue también sin color: su dibujo va sobre una pastilla. */
  .icon {
    position: relative;
    display: grid;
    place-items: center;
    width: 52px;
    height: 28px;
    border-radius: var(--r-full);
    transition: background var(--fast);
  }
  [aria-current] .icon {
    background: var(--n-4);
  }
  .label {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    /* Los cuatro nombres tienen que caber: aquí la letra del sistema crece menos. */
    font-size: calc(13px * min(var(--letter, 1), 1.15));
    font-weight: var(--w-medium);
    line-height: 1.3;
  }
  .badge {
    position: absolute;
    top: -4px;
    left: 30px;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    display: grid;
    place-items: center;
    border: 2px solid var(--panel);
    box-sizing: content-box;
    border-radius: var(--r-full);
    background: var(--accent);
    color: var(--on-accent);
    font-size: 11px;
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
  }
  @media (max-height: 480px) {
    .phone-tabs button {
      flex-direction: row;
      gap: var(--s-1);
    }
  }
</style>
