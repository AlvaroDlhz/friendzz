<script lang="ts">
  import { compare, dateFormat, t, tn } from '../lib/i18n.svelte';
  // Ajustes de un servidor, por secciones. Lo general y los miembros son
  // cosa de su dueño; canales e invitaciones, también de los
  // administradores; lo de «Para ti» es de cada miembro.
  import { untrack } from 'svelte';
  import { call, type Channel, type Invite, type Member, type Server } from '../lib/api';
  import { fold } from '../lib/emoji';
  import { copy } from '../lib/format';
  import { app, message as errorText, type ServerSection } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import PhotoPicker from './PhotoPicker.svelte';
  import Rich from './Rich.svelte';

  let { server, onclose }: { server: Server; onclose: () => void } = $props();

  /** Canales e invitaciones: el dueño y los administradores. */
  const manages = $derived(server.isOwner || server.isAdmin);
  const sections = $derived<{ id: ServerSection; label: string }[]>([
    { id: 'general', label: t('General') },
    ...(manages ? [{ id: 'channels' as const, label: t('Canales') }] : []),
    ...(server.isOwner ? [{ id: 'members' as const, label: t('Miembros') }] : []),
    { id: 'invites', label: t('Invitaciones') },
    { id: 'you', label: t('Para ti') },
  ]);
  /** La sección pedida, o General si esa ya no me corresponde. */
  const section = $derived(
    sections.some((s) => s.id === app.serverSection) ? app.serverSection : 'general',
  );

  let busy = $state(false);

  /** Hace un cambio, refresca lo que se ve y avisa si falla. */
  async function run(action: () => Promise<unknown>, done?: string): Promise<boolean> {
    if (busy) return false;
    busy = true;
    try {
      await action();
      await app.refresh();
      if (done) app.notify(done);
      return true;
    } catch (e) {
      app.notify(errorText(e), 'error');
      return false;
    } finally {
      busy = false;
    }
  }

  // ── General ───────────────────────────────────────────────────────────

  let name = $state(untrack(() => server.name));
  let description = $state(untrack(() => server.description));
  const changed = $derived(
    name.trim() !== server.name || description.trim() !== server.description,
  );

  function saveGeneral(e: SubmitEvent) {
    e.preventDefault();
    void run(async () => {
      if (name.trim() !== server.name) {
        await call('renameServer', { server: server.id, name: name.trim() });
      }
      if (description.trim() !== server.description) {
        await call('setServerDescription', { server: server.id, text: description.trim() });
      }
      name = name.trim();
      description = description.trim();
    }, t('Cambios guardados'));
  }

  // ── Canales ───────────────────────────────────────────────────────────

  /** Canal al que se le está cambiando el nombre. */
  let renaming = $state<{ id: string; name: string } | null>(null);
  /** Canal que se ha pedido eliminar, a falta de confirmarlo. */
  let deleting = $state<string | null>(null);
  let newName = $state('');
  let newKind = $state<'text' | 'voice'>('text');

  const textChannels = $derived(app.channels.filter((c) => c.kind === 'text').length);

  function move(index: number, step: -1 | 1) {
    const ids = app.channels.map((c) => c.id);
    const to = index + step;
    if (to < 0 || to >= ids.length) return;
    [ids[index], ids[to]] = [ids[to], ids[index]];
    void run(() => call('orderChannels', { server: server.id, ids }));
  }

  function saveRename(e: SubmitEvent, channel: Channel) {
    e.preventDefault();
    const next = renaming?.name.trim();
    if (!next || next === channel.name) {
      renaming = null;
      return;
    }
    void run(() => call('renameChannel', { server: server.id, channel: channel.id, name: next })).then(
      (ok) => ok && (renaming = null),
    );
  }

  function remove(channel: Channel) {
    void run(
      () => call('deleteChannel', { server: server.id, channel: channel.id }),
      t('Canal «{name}» eliminado', { name: channel.name }),
    ).then(() => (deleting = null));
  }

  function create(e: SubmitEvent) {
    e.preventDefault();
    const fresh = newName.trim();
    if (!fresh) return;
    void run(() => call('createChannel', { server: server.id, name: fresh, kind: newKind })).then(
      (ok) => ok && (newName = ''),
    );
  }

  // ── Miembros ──────────────────────────────────────────────────────────

  let memberQuery = $state('');
  /** Miembro al que se ha pedido expulsar, a falta de confirmarlo. */
  let expelling = $state<string | null>(null);

  const people = $derived.by(() => {
    const q = fold(memberQuery.trim());
    const rank = (m: Member) => (m.isOwner ? 0 : m.isAdmin ? 1 : 2);
    return app.members
      .filter((m) => !q || fold(m.name).includes(q))
      .sort((a, b) => rank(a) - rank(b) || compare(a.name, b.name));
  });

  function setAdmin(member: Member) {
    void run(
      () => call('setAdmin', { server: server.id, id: member.id, on: !member.isAdmin }),
      member.isAdmin
        ? t('{name} ya no administra el servidor', { name: member.name })
        : t('{name} ahora administra el servidor', { name: member.name }),
    );
  }

  function expel(member: Member) {
    void run(
      () => call('expelMember', { server: server.id, id: member.id }),
      t('Has expulsado a {name}', { name: member.name }),
    ).then(() => (expelling = null));
  }

  // ── Invitaciones ──────────────────────────────────────────────────────

  const HOUR = 3600;
  const lifetimes = $derived([
    { label: tn(30, '{n} minuto', '{n} minutos'), secs: HOUR / 2 },
    { label: tn(1, '{n} hora', '{n} horas'), secs: HOUR },
    { label: tn(1, '{n} día', '{n} días'), secs: 24 * HOUR },
    { label: tn(7, '{n} día', '{n} días'), secs: 7 * 24 * HOUR },
    { label: t('Nunca'), secs: 0 },
  ]);
  const limits = [1, 5, 10, 25, 0];

  let invites = $state<Invite[] | null>(null);
  let lifetime = $state(7 * 24 * HOUR);
  let limit = $state(0);
  let copied = $state<string | null>(null);

  async function loadInvites() {
    try {
      invites = await call<Invite[]>('invites', { server: server.id });
    } catch (e) {
      invites = [];
      app.notify(errorText(e), 'error');
    }
  }

  $effect(() => {
    if (section === 'invites' && server.canInvite) void untrack(loadInvites);
  });

  function createInvite(e: SubmitEvent) {
    e.preventDefault();
    void run(async () => {
      await call('createInvite', {
        server: server.id,
        expiresIn: lifetime || undefined,
        maxUses: limit || undefined,
      });
      await loadInvites();
    });
  }

  function revoke(invite: Invite) {
    void run(async () => {
      await call('revokeInvite', { server: server.id, id: invite.id });
      await loadInvites();
    }, t('Invitación anulada: ese código ya no sirve'));
  }

  async function copyCode(invite: Invite) {
    if (await copy(invite.code)) {
      copied = invite.id;
      setTimeout(() => copied === invite.id && (copied = null), 1800);
    } else {
      app.notify(t('No se pudo copiar el código.'), 'error');
    }
  }

  function toggleInvitesOpen() {
    void run(() => call('setInvitesOpen', { server: server.id, on: !server.invitesOpen }));
  }

  /** «Caduca en 6 días», con la unidad más grande que quepa. */
  function expiry(invite: Invite): string {
    if (invite.expires === null) return t('No caduca');
    const mins = Math.max(1, Math.round((invite.expires - Date.now()) / 60000));
    if (mins < 60) return tn(mins, 'Caduca en {n} minuto', 'Caduca en {n} minutos');
    if (mins < 48 * 60) {
      return tn(Math.round(mins / 60), 'Caduca en {n} hora', 'Caduca en {n} horas');
    }
    return tn(Math.round(mins / (24 * 60)), 'Caduca en {n} día', 'Caduca en {n} días');
  }

  function created(invite: Invite): string {
    return dateFormat({
      day: 'numeric',
      month: 'short',
      hour: '2-digit',
      minute: '2-digit',
    }).format(invite.created);
  }

  function usage(invite: Invite): string {
    if (invite.maxUses !== null) {
      return tn(invite.maxUses, '{used} de {n} uso', '{used} de {n} usos', { used: invite.uses });
    }
    return tn(invite.uses, '{n} uso', '{n} usos');
  }

  // ── Para ti ───────────────────────────────────────────────────────────

  let leaving = $state(false);

  function toggleMuted() {
    void run(() => call('setServerMuted', { server: server.id, on: !server.muted }));
  }

  function leave() {
    const left = server.name;
    void run(() => call('leaveServer', { server: server.id }), t('Has salido de «{name}»', { name: left }));
  }
</script>

<Modal title={t('Ajustes del servidor')} {onclose} wide>
  <div class="layout">
    <div class="nav" role="tablist" aria-label={t('Secciones')} aria-orientation="vertical">
      {#each sections as s (s.id)}
        <button
          role="tab"
          aria-selected={section === s.id}
          onclick={() => (app.serverSection = s.id)}
        >
          {s.label}
        </button>
      {/each}
    </div>

    <div class="content" role="tabpanel">
      {#if section === 'general'}
        {#if server.isOwner}
          <PhotoPicker
            label={t('Icono del servidor')}
            id={server.id}
            name={server.name}
            image={server.icon}
            save={(data) => app.setServerIcon(server.id, data)}
          />
          <form onsubmit={saveGeneral}>
            <div class="field">
              <label for="server-name">{t('Nombre')}</label>
              <input
                id="server-name"
                class="input"
                bind:value={name}
                maxlength="64"
                autocomplete="off"
              />
            </div>
            <div class="field">
              <label for="server-about">{t('Descripción')}</label>
              <input
                id="server-about"
                class="input"
                bind:value={description}
                maxlength="200"
                autocomplete="off"
                placeholder={t('De qué va este servidor (opcional)')}
              />
              <p class="hint">
                {t('La ve todo el que esté en el servidor.')}
                {description.length}/200
              </p>
            </div>
            <button class="btn primary" type="submit" disabled={!name.trim() || !changed || busy}>
              {t('Guardar cambios')}
            </button>
          </form>
        {:else}
          <div class="about">
            <span class="badge">
              {#if server.icon && app.images[server.icon]}
                <img src={app.images[server.icon]} alt="" draggable="false" />
              {:else}
                {server.name.trim().charAt(0).toUpperCase()}
              {/if}
            </span>
            <div class="about-text">
              <strong>{server.name}</strong>
              <span>{server.description || t('Sin descripción.')}</span>
            </div>
          </div>
          <p class="hint">
            {t('Solo quien creó el servidor puede cambiar su nombre, icono y descripción.')}
          </p>
        {/if}
      {:else if section === 'channels'}
        <ul class="channels">
          {#each app.channels as channel, i (channel.id)}
            {@const last = channel.kind === 'text' && textChannels <= 1}
            <li>
              {#if renaming?.id === channel.id}
                <form class="inline" onsubmit={(e) => saveRename(e, channel)}>
                  <!-- svelte-ignore a11y_autofocus -->
                  <input
                    class="input"
                    bind:value={renaming.name}
                    maxlength="64"
                    autocomplete="off"
                    aria-label={t('Nombre del canal')}
                    autofocus
                    onkeydown={(e) => {
                      if (e.key === 'Escape') {
                        e.stopPropagation();
                        e.preventDefault();
                        renaming = null;
                      }
                    }}
                  />
                  <button class="btn primary" type="submit" disabled={busy || !renaming.name.trim()}>
                    {t('Guardar')}
                  </button>
                  <button class="btn quiet" type="button" onclick={() => (renaming = null)}>
                    {t('Cancelar')}
                  </button>
                </form>
              {:else if deleting === channel.id}
                <span class="confirm">
                  <Rich
                    text={channel.kind === 'text'
                      ? t('¿Eliminar {name} y todos sus mensajes? Es para todos y no se puede deshacer.')
                      : t('¿Eliminar {name}? Es para todos y no se puede deshacer.')}
                    values={{ name: channel.name }}
                  />
                </span>
                <button class="btn quiet" onclick={() => (deleting = null)}>{t('No')}</button>
                <button class="btn danger" onclick={() => remove(channel)} disabled={busy}>
                  {t('Sí, eliminar')}
                </button>
              {:else}
                <span class="glyph">
                  <Icon name={channel.kind === 'voice' ? 'volume' : 'hash'} size={16} />
                </span>
                <span class="channel-name">{channel.name}</span>
                <button
                  class="icon-btn"
                  onclick={() => move(i, -1)}
                  disabled={busy || i === 0}
                  title={t('Subir')}
                  aria-label={t('Subir {name}', { name: channel.name })}
                >
                  <Icon name="chevronUp" size={16} />
                </button>
                <button
                  class="icon-btn"
                  onclick={() => move(i, 1)}
                  disabled={busy || i === app.channels.length - 1}
                  title={t('Bajar')}
                  aria-label={t('Bajar {name}', { name: channel.name })}
                >
                  <Icon name="chevronDown" size={16} />
                </button>
                <button
                  class="icon-btn"
                  onclick={() => {
                    deleting = null;
                    renaming = { id: channel.id, name: channel.name };
                  }}
                  disabled={busy}
                  title={t('Cambiar el nombre')}
                  aria-label={t('Cambiar el nombre de {name}', { name: channel.name })}
                >
                  <Icon name="pencil" size={16} />
                </button>
                <button
                  class="icon-btn danger"
                  onclick={() => {
                    renaming = null;
                    deleting = channel.id;
                  }}
                  disabled={busy || last}
                  title={last ? t('El servidor necesita al menos un canal de texto') : t('Eliminar')}
                  aria-label={t('Eliminar {name}', { name: channel.name })}
                >
                  <Icon name="trash" size={16} />
                </button>
              {/if}
            </li>
          {/each}
        </ul>
        <form class="inline new" onsubmit={create}>
          <input
            class="input"
            bind:value={newName}
            maxlength="64"
            autocomplete="off"
            placeholder={t('Canal nuevo')}
            aria-label={t('Nombre del canal nuevo')}
          />
          <select class="input kind" bind:value={newKind} aria-label={t('Tipo de canal')}>
            <option value="text">{t('Texto')}</option>
            <option value="voice">{t('Voz')}</option>
          </select>
          <button class="btn quiet" type="submit" disabled={busy || !newName.trim()}>{t('Crear')}</button>
        </form>
        <p class="hint">{t('El orden y los nombres cambian para todos los miembros.')}</p>
      {:else if section === 'members'}
        <label class="search">
          <Icon name="search" size={16} />
          <input
            type="text"
            bind:value={memberQuery}
            placeholder={t('Buscar miembro')}
            aria-label={t('Buscar miembro')}
            spellcheck="false"
            autocomplete="off"
          />
        </label>
        <ul class="rows people">
          {#each people as member (member.id)}
            <li>
              {#if expelling === member.id}
                <span class="confirm">
                  <Rich
                    text={t(
                      '¿Expulsar a {name}? Deja de ver el servidor. Podrá volver si alguien le da otra invitación.',
                    )}
                    values={{ name: member.name }}
                  />
                </span>
                <button class="btn quiet" onclick={() => (expelling = null)}>{t('No')}</button>
                <button class="btn danger" onclick={() => expel(member)} disabled={busy}>
                  {t('Sí, expulsar')}
                </button>
              {:else}
                <Avatar id={member.id} name={member.name} size={28} status={member.status} />
                <span class="channel-name">{member.name}{member.isMe ? ` ${t('(tú)')}` : ''}</span>
                {#if member.isOwner}
                  <span class="role"><Icon name="crown" size={14} /> {t('Dueño')}</span>
                {:else}
                  {#if member.isAdmin}
                    <span class="role"><Icon name="shield" size={14} /> {t('Admin')}</span>
                  {/if}
                  <button class="btn quiet small" onclick={() => setAdmin(member)} disabled={busy}>
                    {member.isAdmin ? t('Quitar admin') : t('Hacer admin')}
                  </button>
                  <button
                    class="icon-btn danger"
                    onclick={() => (expelling = member.id)}
                    disabled={busy}
                    title={t('Expulsar')}
                    aria-label={t('Expulsar a {name}', { name: member.name })}
                  >
                    <Icon name="userMinus" size={16} />
                  </button>
                {/if}
              {/if}
            </li>
          {:else}
            <li class="none">{t('Nadie se llama así.')}</li>
          {/each}
        </ul>
        <p class="hint">
          {t(
            'Los administradores pueden crear, ordenar y eliminar canales, y decidir quién invita. Solo tú puedes expulsar y nombrar administradores.',
          )}
        </p>
      {:else if section === 'invites'}
        {#if manages}
          <button
            class="switch-row"
            role="switch"
            aria-checked={!server.invitesOpen}
            disabled={busy}
            onclick={toggleInvitesOpen}
          >
            <span class="switch-text">
              <span class="switch-title">{t('Solo el dueño y los administradores invitan')}</span>
              <span class="switch-hint">
                {t('Si lo activas, las invitaciones del resto de miembros dejan de servir.')}
              </span>
            </span>
            <span class="switch" class:on={!server.invitesOpen} aria-hidden="true"></span>
          </button>
        {/if}
        {#if server.canInvite}
          <form class="inline new" onsubmit={createInvite}>
            <label class="pick">
              <span>{t('Caduca')}</span>
              <select class="input" bind:value={lifetime}>
                {#each lifetimes as l (l.secs)}
                  <option value={l.secs}>{l.label}</option>
                {/each}
              </select>
            </label>
            <label class="pick">
              <span>{t('Usos')}</span>
              <select class="input" bind:value={limit}>
                {#each limits as n (n)}
                  <option value={n}>{n || t('Sin límite')}</option>
                {/each}
              </select>
            </label>
            <button class="btn primary" type="submit" disabled={busy}>{t('Crear invitación')}</button>
          </form>
          {#if invites === null}
            <p class="hint"><span class="spinner"></span> {t('Cargando…')}</p>
          {:else if invites.length === 0}
            <p class="empty">
              {t('No tienes invitaciones activas. Crea una y envíale el código a quien quieras invitar.')}
            </p>
          {:else}
            <ul class="rows">
              {#each invites as invite (invite.id)}
                <li>
                  <span class="invite">
                    <span class="terms">{expiry(invite)} · {usage(invite)}</span>
                    {#if invite.created}
                      <span class="meta">{t('Creada el {date}', { date: created(invite) })}</span>
                    {/if}
                  </span>
                  <button class="btn quiet small" onclick={() => copyCode(invite)}>
                    <Icon name={copied === invite.id ? 'check' : 'copy'} size={14} />
                    {copied === invite.id ? t('Copiado') : t('Copiar')}
                  </button>
                  <button
                    class="icon-btn danger"
                    onclick={() => revoke(invite)}
                    disabled={busy}
                    title={t('Anular')}
                    aria-label={t('Anular la invitación')}
                  >
                    <Icon name="trash" size={16} />
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
          <p class="hint">
            {t(
              'Aquí solo ves las tuyas. La entrada pasa por tu equipo: tienes que tener la app abierta cuando alguien use el código.',
            )}
          </p>
        {:else}
          <p class="empty">{t('En este servidor solo invitan el dueño y los administradores.')}</p>
        {/if}
      {:else}
        <button
          class="switch-row"
          role="switch"
          aria-checked={server.muted}
          disabled={busy}
          onclick={toggleMuted}
        >
          <span class="switch-text">
            <span class="switch-title">{t('Silenciar este servidor')}</span>
            <span class="switch-hint">
              {t(
                'No se marca como pendiente en la barra de servidores cuando hay mensajes nuevos. Dentro del servidor sigues viendo qué canales tienen novedades.',
              )}
            </span>
          </span>
          <span class="switch" class:on={server.muted} aria-hidden="true"></span>
        </button>

        <div class="leave">
          <div class="leave-text">
            <strong>{t('Salir del servidor')}</strong>
            {#if server.isOwner}
              <span>{t('El servidor es tuyo: no puedes salir de él.')}</span>
            {:else}
              <span>
                {t('Dejas de verlo y de recibir lo suyo. Para volver necesitarás otra invitación.')}
              </span>
            {/if}
          </div>
          {#if !server.isOwner}
            {#if leaving}
              <button class="btn quiet" onclick={() => (leaving = false)}>{t('No')}</button>
              <button class="btn danger" onclick={leave} disabled={busy}>{t('Sí, salir')}</button>
            {:else}
              <button class="btn quiet out" onclick={() => (leaving = true)}>
                <Icon name="logOut" size={16} /> {t('Salir')}
              </button>
            {/if}
          {/if}
        </div>
      {/if}
    </div>
  </div>
</Modal>

<style>
  .layout {
    display: grid;
    grid-template-columns: 148px minmax(0, 1fr);
    gap: var(--s-5);
    min-height: 340px;
  }
  .nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .nav button {
    height: 34px;
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: 600;
    text-align: left;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .nav button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .nav button[aria-selected='true'] {
    background: var(--n-4);
    color: var(--n-8);
  }
  .content {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    min-width: 0;
  }
  @media (max-width: 600px) {
    .layout {
      grid-template-columns: minmax(0, 1fr);
      gap: var(--s-4);
    }
    .nav {
      flex-direction: row;
    }
  }
  form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  form > .btn {
    align-self: flex-end;
  }

  .about {
    display: flex;
    align-items: center;
    gap: var(--s-4);
  }
  .badge {
    flex: none;
    width: 64px;
    height: 64px;
    display: grid;
    place-items: center;
    overflow: hidden;
    border-radius: var(--r-lg);
    background: var(--n-4);
    color: var(--n-8);
    font-size: var(--t-xl);
    font-weight: 700;
  }
  .badge img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .about-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .about-text strong {
    font-size: var(--t-md);
  }
  .about-text span {
    color: var(--n-6);
    font-size: var(--t-sm);
    overflow-wrap: anywhere;
  }

  .channels {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 320px;
    overflow-y: auto;
  }
  .channels li {
    display: flex;
    align-items: center;
    gap: var(--s-1);
    min-height: 44px;
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    background: var(--n-1);
  }
  .glyph {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    color: var(--n-6);
  }
  .channel-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
  }
  .icon-btn:disabled {
    opacity: 0.35;
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 260px;
    overflow-y: auto;
  }
  .rows li {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-height: 48px;
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    background: var(--n-1);
  }
  .rows li.none {
    justify-content: center;
    background: none;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .people li {
    padding-left: var(--s-3);
    gap: var(--s-3);
  }
  .role {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: 600;
  }
  .btn.small {
    flex: none;
    height: 30px;
    padding: 0 var(--s-3);
    font-size: var(--t-xs);
  }
  .search {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 36px;
    padding: 0 var(--s-3);
    border: 1px solid var(--n-4);
    border-radius: var(--r-sm);
    background: var(--n-0);
    color: var(--n-6);
  }
  .search:focus-within {
    border-color: var(--accent);
  }
  .search input {
    flex: 1;
    min-width: 0;
    background: none;
    border: none;
    outline: none;
    color: var(--n-8);
    font: inherit;
    font-size: var(--t-sm);
  }
  .pick {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    min-width: 0;
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: 600;
  }
  .inline .pick .input {
    flex: none;
  }
  .inline.new:has(.pick) {
    align-items: flex-end;
  }
  .invite {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-left: var(--s-1);
  }
  .terms {
    font-size: var(--t-sm);
    font-weight: 500;
  }
  .meta {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .empty {
    margin: 0;
    padding: var(--s-5) var(--s-4);
    border: 1px dashed var(--n-4);
    border-radius: var(--r-md);
    color: var(--n-6);
    font-size: var(--t-sm);
    text-align: center;
  }
  .icon-btn.danger:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .confirm {
    flex: 1;
    min-width: 0;
    padding: var(--s-1);
    color: var(--n-7);
    font-size: var(--t-sm);
  }
  .inline {
    flex: 1;
    flex-direction: row;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
  }
  .inline.new {
    flex: none;
  }
  .inline .input {
    flex: 1;
    min-width: 0;
    height: 36px;
  }
  .inline .kind {
    flex: none;
    width: 96px;
  }
  .inline > .btn {
    flex: none;
    align-self: auto;
  }

  .switch-row {
    display: flex;
    align-items: center;
    gap: var(--s-4);
    width: 100%;
    padding: var(--s-3);
    border-radius: var(--r-md);
    background: var(--n-0);
    text-align: left;
    transition: background var(--fast);
  }
  .switch-row:hover:not(:disabled) {
    background: var(--n-1);
  }
  .switch-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .switch-title {
    font-weight: 600;
  }
  .switch-hint {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .switch {
    flex: none;
    position: relative;
    width: 36px;
    height: 20px;
    border-radius: var(--r-full);
    background: var(--n-4);
    transition: background var(--fast);
  }
  .switch::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--n-8);
    transition: transform var(--fast);
  }
  .switch.on {
    background: var(--accent);
  }
  .switch.on::after {
    transform: translateX(16px);
    background: var(--on-accent);
  }

  .leave {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid var(--n-4);
    border-radius: var(--r-md);
  }
  .leave-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .leave-text span {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .out {
    color: var(--danger);
  }
  .out:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }
</style>
