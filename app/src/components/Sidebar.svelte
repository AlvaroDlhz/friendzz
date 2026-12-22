<script lang="ts">
  import { t, tError } from '../lib/i18n.svelte';
  import { playingLabel, statusLabel } from '../lib/format';
  import { drafts } from '../lib/drafts.svelte';
  import { app } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';
  import Members from './Members.svelte';
  import { message as errorText } from '../lib/state.svelte';
  import { channelIcon, isCall, type Channel } from '../lib/api';
  import { tablet } from '../lib/tablet.svelte';

  // En iPad y Android el navegador no deja compartir la pantalla: no se ofrece.
  const canShare = $derived(!tablet.on || !tablet.phone && !!navigator.mediaDevices?.getDisplayMedia);

  /** Qué enseña la barra dentro de un servidor. */
  let tab = $state<'channels' | 'members'>('channels');

  const call = $derived(app.voice.current);
  const memberNames = $derived(new Map(app.members.map((m) => [m.id, m.name])));

  function inside(server: string, channel: string) {
    return app.voice.participants.filter((p) => p.server === server && p.channel === channel);
  }

  function join(channel: Channel) {
    app.joinVoice(channel).catch((e) => app.notify(errorText(e), 'error'));
  }

  let starting = $state(false);
  async function startCamera() {
    starting = true;
    // Si no hay cámara o se deniega el permiso, la llamada sigue sin vídeo.
    await act(app.setVideo(true));
    starting = false;
  }

  const act = (action: Promise<void>) => action.catch((e) => app.notify(errorText(e), 'error'));
</script>

{#snippet unsent(chat: string)}
  {#if !(app.view.kind === 'dm' && app.view.chat === chat) && drafts.pending(chat)}
    <span class="unsent">{t('Borrador')}</span>
  {/if}
{/snippet}

<aside class="sidebar">
  {#if app.view.kind === 'server'}
    {@const view = app.view}
    <header>
      <h2 title={app.server?.name}>{app.server?.name ?? ''}</h2>
      <button
        class="icon-btn"
        onclick={() => {
          app.serverSection = 'general';
          app.dialog = 'serverSettings';
        }}
        title={t('Ajustes del servidor')}
        aria-label={t('Ajustes del servidor')}
      >
        <Icon name="settings" />
      </button>
      {#if app.server?.canInvite}
        <button
          class="icon-btn"
          onclick={() => (app.dialog = 'invite')}
          title={t('Invitar a alguien')}
          aria-label={t('Invitar a alguien')}
        >
          <Icon name="userPlus" />
        </button>
      {/if}
    </header>

    <div class="tabs" role="tablist">
      <button role="tab" aria-selected={tab === 'channels'} onclick={() => (tab = 'channels')}>
        {t('Canales')}
      </button>
      <button role="tab" aria-selected={tab === 'members'} onclick={() => (tab = 'members')}>
        {t('Miembros')} <span class="total">{app.members.length}</span>
      </button>
    </div>

    {#if !view.channel && app.channels.length === 0}
      <Skeleton shape="channels" count={8} quiet />
    {:else if tab === 'members'}
      <Members />
    {:else}
    <ul class="channels">
      {#if app.server?.isOwner || app.server?.isAdmin}
        <li>
          <button class="row create" onclick={() => (app.dialog = 'channel')}>
            <Icon name="plus" size={16} />
            <span class="name">{t('Crear canal')}</span>
          </button>
        </li>
      {/if}
      {#each app.channels as channel (channel.id)}
        {#if isCall(channel.kind)}
          {@const video = channel.kind === 'video'}
          {@const people = inside(view.server, channel.id)}
          {@const here = call?.server === view.server && call.channel === channel.id}
          <li>
            <button
              class="row"
              class:joined={here}
              onclick={() => join(channel)}
              title={here
                ? video
                  ? t('Estás en este canal de vídeo')
                  : t('Estás en este canal de voz')
                : video
                  ? t('Entrar al canal de vídeo, con la cámara apagada')
                  : t('Entrar al canal de voz')}
            >
              <Icon name={channelIcon(channel.kind)} size={16} />
              <span class="name">{channel.name}</span>
              {#if people.length > 0}<span class="people">{people.length}</span>{/if}
            </button>
            {#if people.length > 0}
              <ul class="voices">
                {#each people as person (person.id)}
                  {@const name =
                    person.id === app.me?.id
                      ? (app.me?.name ?? '')
                      : (memberNames.get(person.id) ?? person.id.slice(0, 8))}
                  <li class="voice" class:speaking={app.speaking[person.id]}>
                    <Avatar id={person.id} {name} size={24} />
                    <span class="name">{name}</span>
                    {#if person.deafened}
                      <span class="off" title={t('No oye')}><Icon name="headphonesOff" size={14} /></span>
                    {:else if person.muted}
                      <span class="off" title={t('Micrófono silenciado')}>
                        <Icon name="micOff" size={14} />
                      </span>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
          </li>
        {:else}
          {@const unread = app.unread[`${view.server}:${channel.id}`] ?? 0}
          <li>
            <button
              class="row"
              class:active={view.channel === channel.id}
              class:unread={unread > 0}
              onclick={() => app.openChannel(channel.id)}
            >
              <Icon name="hash" size={16} />
              <span class="name">{channel.name}</span>
              {#if view.channel !== channel.id && drafts.pending(view.server, channel.id)}
                <span class="unsent">{t('Borrador')}</span>
              {/if}
              {#if unread > 0}<span class="count">{unread > 99 ? '99+' : unread}</span>{/if}
            </button>
          </li>
        {/if}
      {/each}
    </ul>
    {/if}
  {:else}
    {@const view = app.view}
    <header>
      <h2>{t('Mensajes directos')}</h2>
      <button
        class="icon-btn"
        onclick={() => (app.dialog = 'contact')}
        title={t('Añadir contacto')}
        aria-label={t('Añadir contacto')}
      >
        <Icon name="userPlus" />
      </button>
    </header>

    {#if app.notesChat}
      <!-- Siempre está, aunque no haya contactos. -->
      <div class="fixed">
        <button
          class="row tall"
          class:active={view.kind === 'dm' && view.chat === app.notesChat}
          onclick={() => app.notesChat && app.openDm(app.notesChat)}
        >
          <span class="notes"><Icon name="notes" size={18} /></span>
          <span class="who">
            <span class="name">{t('Notas privadas')}</span>
            <span class="hint phrase">{t('Solo las ves tú')}</span>
          </span>
          {@render unsent(app.notesChat)}
        </button>
      </div>
    {/if}
    {#if app.contacts.length === 0}
      <div class="empty">
        <p>{t('Todavía no tienes contactos.')}</p>
        <p class="hint">{t('Intercambia tu código con alguien para empezar a hablar.')}</p>
        <button class="btn quiet" onclick={() => (app.dialog = 'contact')}>{t('Añadir contacto')}</button>
      </div>
    {:else}
      <ul class="contacts">
        {#each app.contacts as contact (contact.id)}
          {@const unread = app.unread[contact.chat] ?? 0}
          <li>
            <button
              class="row tall"
              class:active={view.kind === 'dm' && view.chat === contact.chat}
              class:unread={unread > 0}
              onclick={() => app.openDm(contact.chat)}
            >
              <Avatar id={contact.id} name={contact.name} size={32} status={contact.status} />
              <span class="who">
                <span class="name">{contact.name}</span>
                {#if contact.activity}
                  <span class="hint phrase" title={playingLabel(contact.activity)}>
                    {playingLabel(contact.activity)}
                  </span>
                {:else if contact.statusText}
                  <span class="hint phrase" title={contact.statusText}>{contact.statusText}</span>
                {/if}
              </span>
              {@render unsent(contact.chat)}
              {#if unread > 0}<span class="count">{unread > 99 ? '99+' : unread}</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}

  <footer>
    {#if call}
      <div class="call">
        <div class="call-info">
          <span class="call-state" class:warn={!!call.error}>
            {call.error ? t('Voz con problemas') : t('Voz conectada')}
          </span>
          <span class="hint phrase" title={call.error ? tError(call.error) : undefined}>
            {call.error
              ? tError(call.error)
              : `${app.voiceLabel?.channel ?? t('Canal de voz')} · ${app.voiceLabel?.server ?? ''}`}
          </span>
        </div>
        {#if app.voiceLabel?.kind === 'video' && !call.video}
          <!-- Nunca se enciende sola: en un canal de vídeo, el botón grande. -->
          <button class="btn primary camera" disabled={starting} onclick={startCamera}>
            <Icon name="video" size={16} />
            {t('Encender la cámara')}
          </button>
        {/if}
        <div class="call-actions">
          <button
            class:off={call.muted || call.deafened}
            onclick={() => act(app.setVoice({ muted: !(call.muted || call.deafened) }))}
            aria-pressed={call.muted || call.deafened}
            title={call.muted || call.deafened ? t('Activar micrófono') : t('Silenciar micrófono')}
            aria-label={call.muted || call.deafened ? t('Activar micrófono') : t('Silenciar micrófono')}
          >
            <Icon name={call.muted || call.deafened ? 'micOff' : 'mic'} size={18} />
          </button>
          <button
            class:off={call.deafened}
            onclick={() => act(app.setVoice({ deafened: !call.deafened }))}
            aria-pressed={call.deafened}
            title={call.deafened ? t('Volver a oír') : t('Dejar de oír')}
            aria-label={call.deafened ? t('Volver a oír') : t('Dejar de oír')}
          >
            <Icon name={call.deafened ? 'headphonesOff' : 'headphones'} size={18} />
          </button>
          <button
            class:on={call.video}
            onclick={() => act(app.setVideo(!call.video))}
            aria-pressed={call.video}
            title={call.video ? t('Apagar la cámara') : t('Encender la cámara')}
            aria-label={call.video ? t('Apagar la cámara') : t('Encender la cámara')}
          >
            <Icon name={call.video ? 'video' : 'videoOff'} size={18} />
          </button>
          {#if canShare || tablet.phone}
          <button
            class:on={call.screen}
            onclick={() => {
              if (!canShare) app.notify(t('Desde el navegador de un teléfono no se puede compartir la pantalla. La de los demás sí se ve.'));
              else act(call.screen ? app.setScreen(false) : app.shareScreen());
            }}
            class:unable={!canShare}
            aria-disabled={!canShare}
            aria-pressed={call.screen}
            title={call.screen ? t('Dejar de compartir la pantalla') : t('Compartir pantalla')}
            aria-label={call.screen ? t('Dejar de compartir la pantalla') : t('Compartir pantalla')}
          >
            <Icon name="screenShare" size={18} />
          </button>
          {/if}
          <button
            class="leave"
            onclick={() => act(app.leaveVoice())}
            title={t('Salir del canal de voz')}
            aria-label={t('Salir del canal de voz')}
          >
            <Icon name="hangUp" size={18} />
          </button>
        </div>
      </div>
    {/if}
    <button
      class="me"
      onclick={() => {
        app.settingsSection = 'profile';
        app.dialog = 'settings';
      }}
      title={t('Tu perfil')}
    >
      <Avatar id={app.me?.id ?? ''} name={app.me?.name ?? ''} size={32} status={app.me?.status ?? 'online'} />
      <span class="who">
        <span class="name">{app.me?.name}</span>
        {#if app.me?.activity}
          <span class="hint phrase" title={t('Los demás ven a qué juegas')}>
            {playingLabel(app.me.activity)}
          </span>
        {:else}
          <span class="hint phrase" title={app.me?.statusText || undefined}>
            {app.me?.statusText || statusLabel(app.me?.status ?? 'online')}
          </span>
        {/if}
      </span>
    </button>
  </footer>
</aside>

<style>
  .sidebar {
    width: var(--sidebar-w);
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border-left: 1px solid var(--line);
    min-height: 0;
  }
  header {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-1);
    height: var(--top-h);
    padding: 0 var(--s-2) 0 var(--s-4);
    border-bottom: 1px solid var(--line);
  }
  h2 {
    flex: 1;
    min-width: 0;
    font-size: var(--t-sm);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tabs {
    flex: none;
    display: flex;
    gap: 2px;
    margin: var(--s-2);
    padding: 3px;
    background: var(--n-0);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .tabs button {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    height: 28px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tabs button:hover {
    color: var(--n-8);
  }
  .tabs button[aria-selected='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .total {
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
    color: var(--n-6);
    font-variant-numeric: tabular-nums;
  }
  .row.create {
    color: var(--n-6);
    margin-bottom: var(--s-1);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0 var(--s-2);
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
  }
  ul.contacts {
    padding-top: 2px;
  }
  .fixed {
    flex: none;
    padding: var(--s-2) var(--s-2) 0;
  }
  .notes {
    flex: none;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: var(--r-md);
    border: 1px solid var(--line);
    background: var(--n-3);
    color: var(--n-7);
  }
  .row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--row);
    padding: 0 var(--s-2);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    text-align: left;
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .row.tall {
    height: 48px;
    gap: var(--s-3);
  }
  .row:hover {
    background: var(--n-2);
    color: var(--n-8);
  }
  .row.active {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .row.unread {
    color: var(--n-8);
    font-weight: var(--w-medium);
  }
  .row.joined {
    color: var(--accent);
  }
  .unsent {
    flex: none;
    margin-left: auto;
    color: var(--n-6);
    font-size: var(--t-xs);
    font-style: italic;
  }
  .people {
    flex: none;
    min-width: 22px;
    padding: 1px 6px;
    border: 1px solid var(--line);
    border-radius: var(--r-xs);
    background: var(--n-2);
    text-align: center;
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
    color: var(--n-6);
  }
  ul.voices {
    flex: none;
    overflow: visible;
    margin-left: var(--s-4);
    padding: 2px 0 var(--s-1) var(--s-2);
    border-left: 1px solid var(--line-strong);
    gap: 0;
  }
  .voice {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 32px;
    padding: 0 var(--s-2);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .voice :global(.avatar) {
    border-radius: var(--r-sm);
    box-shadow: 0 0 0 2px transparent;
    transition: box-shadow var(--fast);
  }
  .voice.speaking {
    color: var(--n-8);
  }
  .voice.speaking :global(.avatar) {
    box-shadow: 0 0 0 2px var(--accent);
  }
  .voice .off {
    flex: none;
    display: grid;
    color: var(--danger);
  }
  .call {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-2);
    margin-bottom: var(--s-2);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-2);
  }
  .call-info {
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.3;
  }
  .call-state {
    color: var(--accent);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .call-state.warn {
    color: var(--warning);
  }
  .camera {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
  }
  .call-actions {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: var(--s-1);
  }
  .call-actions button {
    display: grid;
    place-items: center;
    height: 32px;
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--n-7);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .call-actions button:hover {
    background: var(--n-4);
    color: var(--n-8);
  }
  .call-actions button.off {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .call-actions button.on {
    background: var(--accent);
    color: var(--on-accent);
  }
  .call-actions button.leave:hover {
    background: var(--danger);
    color: var(--on-danger);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .count {
    flex: none;
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    display: grid;
    place-items: center;
    border-radius: var(--r-xs);
    background: var(--accent);
    color: var(--on-accent);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
  }
  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--s-2);
    padding: var(--s-5) var(--s-4);
  }
  .empty .btn {
    margin-top: var(--s-3);
  }
  footer {
    flex: none;
    padding: var(--s-2);
    border-top: 1px solid var(--line);
  }
  .me {
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2);
    border-radius: var(--r-sm);
    text-align: left;
    transition: background var(--fast);
  }
  .me:hover {
    background: var(--n-2);
  }
  .phrase {
    font-size: var(--t-xs);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row .who {
    flex: 1;
  }
  .row .phrase {
    font-weight: 400;
    color: var(--n-6);
  }
  .who {
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.3;
  }
  .me .who .name {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
</style>
