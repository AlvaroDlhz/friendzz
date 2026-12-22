<script lang="ts">
  import { spell } from '../lib/spell.svelte';
  import { compare, dateFormat, t, tn } from '../lib/i18n.svelte';
  // Ajustes de un servidor, por secciones. Lo general y eliminarlo son
  // cosa de su dueño; canales, miembros e invitaciones, también de los
  // administradores; lo de «Para ti» es de cada miembro.
  import { tick, untrack } from 'svelte';
  import { call, channelIcon, type Ban, type Channel, type Invite, type Member, type Server } from '../lib/api';
  import { fold } from '../lib/emoji';
  import { DEFAULT_FILE_LIMIT, FILE_LIMITS, formatSize } from '../lib/files.svelte';
  import { copy } from '../lib/format';
  import { Steps } from '../lib/phone.svelte';
  import { READY } from '../lib/ready';
  import { app, message as errorText, type ServerSection } from '../lib/state.svelte';
  import { account } from '../lib/account.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';
  import Modal from './Modal.svelte';
  import NewChannel from './NewChannel.svelte';
  import PhotoPicker from './PhotoPicker.svelte';
  import Rich from './Rich.svelte';

  let { server, onclose }: { server: Server; onclose: () => void } = $props();

  /** Canales e invitaciones: el dueño y los administradores. */
  const manages = $derived(server.isOwner || server.isAdmin);
  const sections = $derived<{ id: ServerSection; label: string }[]>([
    { id: 'general', label: t('General') },
    ...(manages ? [{ id: 'channels' as const, label: t('Canales') }] : []),
    ...(manages ? [{ id: 'members' as const, label: t('Miembros') }] : []),
    { id: 'invites', label: t('Invitaciones') },
    { id: 'host', label: t('Alojamiento') },
    { id: 'you', label: t('Para ti') },
    ...(server.isOwner ? [{ id: 'danger' as const, label: t('Zona de peligro') }] : []),
  ]);
  /** La sección pedida, o General si esa ya no me corresponde. */
  const section = $derived(
    sections.some((s) => s.id === app.serverSection) ? app.serverSection : 'general',
  );

  /** En teléfono, primero la lista; a «Invitaciones» se llega directamente. */
  const steps = new Steps(app.serverSection === 'general');

  let busy = $state(false);

  /** Lo que ocupan en este equipo los archivos del servidor. */
  let storage = $state<number | null>(null);
  $effect(() => {
    if (section !== 'general' || !server.isOwner) return;
    void server.fileLimit;
    call<number>('serverStorage', { server: server.id }).then(
      (bytes) => (storage = bytes),
      () => (storage = null),
    );
  });

  async function changeFileLimit(e: Event & { currentTarget: HTMLSelectElement }) {
    const select = e.currentTarget;
    const bytes = Number(select.value);
    const ok = await run(
      () => call('setServerFileLimit', { server: server.id, bytes }),
      t('Ahora se pueden enviar archivos de hasta {max}.', { max: formatSize(bytes) }),
    );
    if (!ok) select.value = String(server.fileLimit);
  }

  function toggleFilesOpen() {
    void run(() => call('setServerFilesOpen', { server: server.id, on: !server.filesOpen }));
  }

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
  /** El asistente de crear un canal, encima de esta ventana. */
  let creating = $state(false);
  let channelList = $state<HTMLElement>();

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

  // ── Miembros ──────────────────────────────────────────────────────────

  let memberQuery = $state('');
  /** Miembro con las opciones de moderación desplegadas. */
  let managing = $state<string | null>(null);
  /** Expulsión o veto pedido, a falta de confirmarlo. */
  let confirming = $state<{ id: string; kind: 'expel' | 'ban' } | null>(null);
  /** Vetados del servidor: solo los ve su dueño. */
  let bans = $state<Ban[]>([]);

  const silences = $derived([
    { label: tn(10, '{n} minuto', '{n} minutos'), secs: 600 },
    { label: tn(1, '{n} hora', '{n} horas'), secs: 3600 },
    { label: tn(1, '{n} día', '{n} días'), secs: 86400 },
    { label: t('Hasta que lo quite'), secs: null },
  ]);

  /** El @ que el dueño le está poniendo a un miembro que lo tenía repetido. */
  let fixing = $state('');

  function fixHandle(e: SubmitEvent, member: Member) {
    e.preventDefault();
    const next = fixing.trim().replace(/^@+/, '').toLowerCase();
    if (!next) return;
    void run(
      () => call('setMemberHandle', { server: server.id, id: member.id, text: next }),
      t('{name} es ahora @{handle} en este servidor', { name: member.name, handle: next }),
    ).then((ok) => ok && (fixing = ''));
  }

  /** Puedo moderar a ese miembro: ni a mí, ni al dueño, ni un admin a otro. */
  function moderable(member: Member): boolean {
    if (member.isMe || member.isOwner) return false;
    return server.isOwner || !member.isAdmin;
  }

  async function loadBans() {
    try {
      bans = await call<Ban[]>('bans', { server: server.id });
    } catch (e) {
      bans = [];
      app.notify(errorText(e), 'error');
    }
  }

  $effect(() => {
    if (section === 'members' && server.isOwner) void untrack(loadBans);
  });

  function moment(ms: number): string {
    return dateFormat({ day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }).format(ms);
  }

  function silence(member: Member, secs: number | null) {
    void run(
      () => call('silenceMember', { server: server.id, id: member.id, seconds: secs ?? undefined }),
      secs === 0
        ? t('{name} ya puede escribir', { name: member.name })
        : t('Has silenciado a {name}', { name: member.name }),
    );
  }

  function ban(member: Member) {
    void run(async () => {
      await call('banMember', { server: server.id, id: member.id });
      await loadBans();
    }, t('Has vetado a {name}', { name: member.name })).then(() => {
      confirming = null;
      managing = null;
    });
  }

  function unban(banned: Ban) {
    void run(async () => {
      await call('unbanMember', { server: server.id, id: banned.id });
      await loadBans();
    }, t('{name} puede volver a entrar con una invitación', { name: banned.name }));
  }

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
    ).then(() => {
      confirming = null;
      managing = null;
    });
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
      const found = await call<Invite[]>('invites', { server: server.id });
      // Con la cuenta en varios dispositivos, las anuladas van al final.
      const all = READY.devices ? account.demoInvites(server.id, found) : found;
      invites = [...all.filter((i) => !i.voided), ...all.filter((i) => i.voided)];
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

  /** Una nueva con los mismos límites que la anulada. */
  function recreate(invite: Invite) {
    void run(async () => {
      await call('createInvite', {
        server: server.id,
        expiresIn: invite.expires === null ? undefined : Math.round((invite.expires - invite.created) / 1000),
        maxUses: invite.maxUses ?? undefined,
      });
      if (READY.devices) account.dismissVoided(server.id, invite.id);
      await loadInvites();
    }, t('Invitación nueva creada'));
  }

  function dismissVoided(invite: Invite) {
    // Con el motor: quitarla de la lista. De prueba, solo en pantalla.
    account.dismissVoided(server.id, invite.id);
    void loadInvites();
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

  // ── Alojamiento ───────────────────────────────────────────────────────

  /** Lo aloja este equipo. */
  const hosting = $derived(server.host?.mine ?? false);
  /** Pidiendo confirmación para cambiarlo. */
  let hostAsk = $state(false);

  function setHosted(on: boolean) {
    void run(
      () => call('setServerHosted', { server: server.id, on }),
      on ? t('Este equipo aloja el servidor') : t('Este equipo ya no aloja el servidor'),
    ).then(() => {
      hostAsk = false;
    });
  }

  let leaving = $state(false);

  type NotifyLevel = 'all' | 'mentions' | 'none';
  const notifyLevel = $derived<NotifyLevel>(
    server.muted ? 'none' : server.notifyAll ? 'all' : 'mentions',
  );
  const notifyLevels = $derived<{ id: NotifyLevel; title: string; hint: string }[]>([
    {
      id: 'all',
      title: t('Todos los mensajes'),
      hint: t('Un aviso del sistema con cada mensaje de cualquier canal.'),
    },
    {
      id: 'mentions',
      title: t('Solo menciones'),
      hint: t('Aviso solo cuando te mencionan. Lo demás se marca como pendiente, sin avisar.'),
    },
    {
      id: 'none',
      title: t('Silenciado'),
      hint: t(
        'No se marca como pendiente en la barra de servidores. Solo te enteras si te mencionan.',
      ),
    },
  ]);
  function setNotify(kind: NotifyLevel) {
    if (kind === notifyLevel) return;
    void run(() => call('setServerNotify', { server: server.id, kind }));
  }

  function leave() {
    const left = server.name;
    void run(() => call('leaveServer', { server: server.id }), t('Has salido de «{name}»', { name: left }));
  }

  // ── Zona de peligro ───────────────────────────────────────────────────

  /** El nombre del servidor, tecleado para confirmar que se elimina. */
  let typed = $state('');
  const sure = $derived(typed.trim() === server.name.trim());

  function destroy(e: SubmitEvent) {
    e.preventDefault();
    if (!sure) return;
    const gone = server.name;
    void run(
      () => call('deleteServer', { server: server.id }),
      t('Has eliminado «{name}»', { name: gone }),
    );
  }
</script>

<Modal
  title={steps.inside ? (sections.find((s) => s.id === section)?.label ?? '') : t('Ajustes del servidor')}
  onback={steps.inside ? steps.back : undefined}
  {onclose}
  wide
>
  <div class="layout" data-step={steps.now}>
    <div class="nav" role="tablist" aria-label={t('Secciones')} aria-orientation="vertical">
      {#each sections as s (s.id)}
        <button
          role="tab"
          aria-selected={section === s.id}
          onclick={() => {
            app.serverSection = s.id;
            steps.enter();
          }}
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
                spellcheck={spell.on}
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
          <div class="file-limit">
            <div class="field">
              <label for="server-file-limit">{t('Tamaño máximo de cada archivo')}</label>
              <select
                id="server-file-limit"
                class="input"
                value={server.fileLimit}
                onchange={changeFileLimit}
                disabled={busy}
              >
                {#each FILE_LIMITS as bytes (bytes)}
                  <option value={bytes}>{formatSize(bytes)}</option>
                {/each}
              </select>
              <p class="hint">
                {t('Vale para lo que se envíe desde ahora; lo ya enviado se queda como está.')}
                {#if storage}
                  {t('Los archivos de este servidor ocupan {size} en este equipo.', {
                    size: formatSize(storage),
                  })}
                {/if}
              </p>
            </div>
            {#if server.fileLimit > DEFAULT_FILE_LIMIT}
              <p class="hint old-clients">
                {t('Quien no tenga la última versión de friendzz no verá los archivos de más de 100 MB.')}
              </p>
            {/if}
            <button
              class="switch-row"
              role="switch"
              aria-checked={!server.filesOpen}
              disabled={busy}
              onclick={toggleFilesOpen}
            >
              <span class="switch-text">
                <span class="switch-title">
                  {t('Solo el dueño y los administradores envían archivos')}
                </span>
                <span class="switch-hint">
                  {t(
                    'El resto de miembros sigue pudiendo escribir y enviar enlaces y stickers. Lo ya enviado se queda como está.',
                  )}
                </span>
              </span>
              <span class="switch" class:on={!server.filesOpen} aria-hidden="true"></span>
            </button>
            {#if !server.filesOpen}
              <p class="hint old-clients">
                {t('Quien no tenga la última versión de friendzz seguirá viendo los archivos de cualquier miembro.')}
              </p>
            {/if}
          </div>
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
            {t('Se pueden enviar archivos de hasta {max}.', { max: formatSize(server.fileLimit) })}
            {#if !server.filesOpen}
              {t('Solo el dueño y los administradores envían archivos.')}
            {/if}
          </p>
        {/if}
      {:else if section === 'channels'}
        <ul class="channels" bind:this={channelList}>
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
                  <Icon name={channelIcon(channel.kind)} size={16} />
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
        <button class="btn quiet add" onclick={() => (creating = true)}>
          <Icon name="plus" size={16} />
          {t('Crear canal')}
        </button>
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
            <li class:open={managing === member.id}>
              {#if confirming?.id === member.id}
                <span class="confirm">
                  <Rich
                    text={confirming.kind === 'ban'
                      ? t(
                          '¿Vetar a {name}? Sale del servidor, se borran sus mensajes y no podrá volver aunque tenga una invitación.',
                        )
                      : t(
                          '¿Expulsar a {name}? Deja de ver el servidor. Podrá volver si alguien le da otra invitación.',
                        )}
                    values={{ name: member.name }}
                  />
                </span>
                <button class="btn quiet" onclick={() => (confirming = null)}>{t('No')}</button>
                <button
                  class="btn danger"
                  onclick={() => (confirming?.kind === 'ban' ? ban(member) : expel(member))}
                  disabled={busy}
                >
                  {confirming.kind === 'ban' ? t('Sí, vetar') : t('Sí, expulsar')}
                </button>
              {:else}
                <div class="who">
                  <Avatar id={member.id} name={member.name} size={28} status={member.status} />
                  <span class="channel-name">
                    {member.name}{member.isMe ? ` ${t('(tú)')}` : ''}
                    <span class="at">@{member.handle}</span>
                  </span>
                  {#if member.handleClash}
                    <span class="role muted" title={t('Otro miembro tenía ese @ antes')}>
                      {t('@ repetido')}
                    </span>
                  {/if}
                  {#if member.silenced}
                    <span
                      class="role muted"
                      title={member.silencedUntil
                        ? t('Silenciado hasta el {date}', { date: moment(member.silencedUntil) })
                        : undefined}
                    >
                      <Icon name="micOff" size={14} /> {t('Silenciado')}
                    </span>
                  {/if}
                  {#if member.isOwner}
                    <span class="role"><Icon name="crown" size={14} /> {t('Dueño')}</span>
                  {:else if member.isAdmin}
                    <span class="role"><Icon name="shield" size={14} /> {t('Admin')}</span>
                  {/if}
                  {#if moderable(member)}
                    <button
                      class="btn quiet small"
                      aria-expanded={managing === member.id}
                      onclick={() => {
                        managing = managing === member.id ? null : member.id;
                        fixing = '';
                      }}
                    >
                      {t('Moderar')}
                      <Icon name={managing === member.id ? 'chevronUp' : 'chevronDown'} size={14} />
                    </button>
                  {/if}
                </div>
                {#if managing === member.id && moderable(member)}
                  <div class="tools">
                    <div class="tool">
                      <span class="tool-label">
                        {#if member.silenced}
                          {member.silencedUntil
                            ? t('Silenciado hasta el {date}', { date: moment(member.silencedUntil) })
                            : t('Silenciado hasta que se lo quiten')}
                        {:else}
                          {t('Silenciar durante')}
                        {/if}
                      </span>
                      {#if member.silenced}
                        <button class="btn quiet small" onclick={() => silence(member, 0)} disabled={busy}>
                          {t('Quitar silencio')}
                        </button>
                      {:else}
                        {#each silences as s (s.secs)}
                          <button
                            class="btn quiet small"
                            onclick={() => silence(member, s.secs)}
                            disabled={busy}
                          >
                            {s.label}
                          </button>
                        {/each}
                      {/if}
                    </div>
                    {#if server.isOwner && (member.handleClash || member.handleFixed)}
                      <form class="tool" onsubmit={(e) => fixHandle(e, member)}>
                        <label class="tool-label" for="fix-handle">
                          {member.handleFixed
                            ? t('Le pusiste este @ aquí. Cambiarlo por')
                            : t('Su @ está repetido. Ponerle aquí')}
                        </label>
                        <input
                          id="fix-handle"
                          class="input fix"
                          bind:value={fixing}
                          maxlength="21"
                          placeholder={t('@nuevo')}
                          autocomplete="off"
                          spellcheck="false"
                        />
                        <button class="btn quiet small" type="submit" disabled={busy || !fixing.trim()}>
                          {t('Guardar')}
                        </button>
                      </form>
                    {/if}
                    {#if server.isOwner}
                      <div class="tool">
                        <button class="btn quiet small" onclick={() => setAdmin(member)} disabled={busy}>
                          <Icon name="shield" size={14} />
                          {member.isAdmin ? t('Quitar admin') : t('Hacer admin')}
                        </button>
                        <span class="grow"></span>
                        <button
                          class="btn quiet small out"
                          onclick={() => (confirming = { id: member.id, kind: 'expel' })}
                          disabled={busy}
                        >
                          <Icon name="userMinus" size={14} /> {t('Expulsar')}
                        </button>
                        <button
                          class="btn quiet small out"
                          onclick={() => (confirming = { id: member.id, kind: 'ban' })}
                          disabled={busy}
                        >
                          <Icon name="x" size={14} /> {t('Vetar')}
                        </button>
                      </div>
                    {/if}
                  </div>
                {/if}
              {/if}
            </li>
          {:else}
            <li class="none">{t('Nadie se llama así.')}</li>
          {/each}
        </ul>
        {#if server.isOwner && bans.length > 0}
          <h3 class="sub">{t('Vetados')}</h3>
          <ul class="rows people">
            {#each bans as banned (banned.id)}
              <li>
                <div class="who">
                  <Avatar id={banned.id} name={banned.name} size={28} />
                  <span class="channel-name">{banned.name}</span>
                  <button class="btn quiet small" onclick={() => unban(banned)} disabled={busy}>
                    {t('Quitar veto')}
                  </button>
                </div>
              </li>
            {/each}
          </ul>
        {/if}
        <p class="hint">
          {server.isOwner
            ? t(
                'Los administradores gestionan canales e invitaciones, eliminan mensajes y silencian a miembros. Solo tú puedes expulsar, vetar y nombrar administradores.',
              )
            : t(
                'Como administrador puedes silenciar a miembros y eliminar sus mensajes desde el chat. Expulsar y vetar es cosa del dueño.',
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
            <Skeleton shape="box" />
          {:else if invites.length === 0}
            <p class="empty">
              {t('No tienes invitaciones activas. Crea una y envíale el código a quien quieras invitar.')}
            </p>
          {:else}
            <ul class="rows">
              {#each invites as invite (invite.id)}
                {#if invite.voided}
                  <li class="voided">
                    <span class="invite">
                      <span class="terms">
                        <span class="tag">{t('Anulada')}</span>
                        {usage(invite)}
                      </span>
                      <span class="meta">{t('Se quitó un dispositivo que la conocía. Quien ya entró con ella se queda.')}</span>
                    </span>
                    <button class="btn quiet small" onclick={() => recreate(invite)} disabled={busy}>
                      <Icon name="plus" size={14} />
                      {t('Crear otra')}
                    </button>
                    <button
                      class="icon-btn"
                      onclick={() => dismissVoided(invite)}
                      title={t('Quitar de la lista')}
                      aria-label={t('Quitar de la lista')}
                    >
                      <Icon name="x" size={16} />
                    </button>
                  </li>
                {:else}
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
                {/if}
              {/each}
            </ul>
          {/if}
          <p class="hint">
            {#if server.host && !server.host.mine}
              {t(
                'Aquí solo ves las tuyas. La entrada pasa por el equipo de {name}, que aloja el servidor: tiene que estar encendido cuando alguien use el código.',
                { name: server.host.name },
              )}
            {:else}
              {t(
                'Aquí solo ves las tuyas. La entrada pasa por tu equipo: tienes que tener la app abierta cuando alguien use el código.',
              )}
            {/if}
          </p>
        {:else}
          <p class="empty">{t('En este servidor solo invitan el dueño y los administradores.')}</p>
        {/if}
      {:else if section === 'host'}
        {#if server.isOwner}
          <button
            class="switch-row"
            role="switch"
            aria-checked={hosting}
            disabled={busy || hostAsk}
            onclick={() => (hostAsk = true)}
          >
            <span class="switch-text">
              <span class="switch-title">{t('Alojar este servidor en este equipo')}</span>
              <span class="switch-hint">
                {t(
                  'Tu equipo lo guarda entero y se lo da a los demás, para que no dependa de quién esté conectado.',
                )}
              </span>
            </span>
            <span class="switch" class:on={hosting} aria-hidden="true"></span>
          </button>
          {#if hostAsk && !hosting}
            <div class="host-ask">
              <strong>
                <Rich text={t('¿Alojar {name} en este equipo?')} values={{ name: server.name }} />
              </strong>
              <ul>
                <li>
                  {t(
                    'Guardará todos los mensajes y archivos del servidor, también los que no se descargan solos.',
                  )}
                </li>
                <li>
                  {t('Los invitados de cualquier miembro entrarán por tu equipo, esté o no quien invitó.')}
                </li>
                <li>
                  {t('Al cerrar la ventana, friendzz seguirá en marcha en la bandeja del sistema.')}
                </li>
                <li>
                  {t('Solo funciona mientras tu equipo esté encendido y con conexión.')}
                </li>
              </ul>
              <div class="host-actions">
                <button class="btn quiet" onclick={() => (hostAsk = false)}>{t('Cancelar')}</button>
                <button class="btn primary" onclick={() => setHosted(true)} disabled={busy}>
                  {t('Alojar aquí')}
                </button>
              </div>
            </div>
          {:else if hostAsk}
            <div class="host-ask">
              <strong>{t('¿Dejar de alojarlo?')}</strong>
              <p>
                {t(
                  'No se borra nada. Los mensajes volverán a llegar solo cuando coincidáis conectados, y cada invitación dependerá de quien la hizo.',
                )}
              </p>
              <div class="host-actions">
                <button class="btn quiet" onclick={() => (hostAsk = false)}>{t('No')}</button>
                <button class="btn danger" onclick={() => setHosted(false)} disabled={busy}>
                  {t('Sí, dejar de alojar')}
                </button>
              </div>
            </div>
          {:else if hosting}
            <p class="hint">
              {t(
                'Deja friendzz abierto: al cerrar la ventana sigue en la bandeja del sistema. Si apagas el equipo, el servidor funciona como antes hasta que vuelvas.',
              )}
            </p>
          {/if}
        {:else if server.host}
          <div class="host-card">
            <span class="host-icon"><Icon name="host" size={20} /></span>
            <span class="host-text">
              <span class="host-name">
                {t('Alojado por {name}', { name: server.host.name || t('su dueño') })}
              </span>
              <span class="host-state" class:on={server.host.online}>
                <span class="dot" aria-hidden="true"></span>
                {server.host.online ? t('Conectado') : t('Sin conexión ahora mismo')}
              </span>
            </span>
          </div>
          <p class="hint">
            {t(
              'Su equipo guarda el servidor entero. Mientras esté encendido, recibes lo que te hayas perdido y entran los invitados aunque quien invitó no esté.',
            )}
          </p>
        {:else}
          <p class="empty">
            {t(
              'Este servidor no está alojado en ningún equipo: los mensajes llegan cuando coincides conectado con alguien que ya los tenga.',
            )}
          </p>
        {/if}
      {:else if section === 'danger'}
        <form class="doom" onsubmit={destroy}>
          <strong>{t('Eliminar servidor')}</strong>
          <p>
            {t(
              'Desaparece para todos sus miembros, con sus canales, mensajes y archivos. No se puede deshacer.',
            )}
          </p>
          <div class="field">
            <label for="server-doom">
              <Rich
                text={t('Escribe {name} para confirmar')}
                values={{ name: server.name }}
              />
            </label>
            <input
              id="server-doom"
              class="input"
              bind:value={typed}
              autocomplete="off"
              spellcheck="false"
            />
          </div>
          <button class="btn danger" type="submit" disabled={!sure || busy}>
            <Icon name="trash" size={16} /> {t('Eliminar servidor')}
          </button>
        </form>
      {:else}
        <div class="field">
          <span class="label" id="notify-label">{t('Avisos de este servidor')}</span>
          <div class="levels" role="radiogroup" aria-labelledby="notify-label">
            {#each notifyLevels as level (level.id)}
              <button
                class="level"
                role="radio"
                aria-checked={notifyLevel === level.id}
                disabled={busy}
                onclick={() => setNotify(level.id)}
              >
                <span class="radio" class:on={notifyLevel === level.id} aria-hidden="true"></span>
                <span class="switch-text">
                  <span class="switch-title">{level.title}</span>
                  <span class="switch-hint">{level.hint}</span>
                </span>
              </button>
            {/each}
          </div>
        </div>

        {#if READY.hideServers}
          <div class="leave">
            <div class="leave-text">
              <strong>{t('Quitar de mi lista')}</strong>
              <span>{t('Deja de verse y de avisarte, solo en este navegador. No sales de él ni se borra nada.')}</span>
            </div>
            <button class="btn quiet" onclick={() => app.askHide(server, 'serverSettings')}>
              <Icon name="eyeOff" size={16} /> {t('Quitar')}
            </button>
          </div>
        {/if}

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

{#if creating}
  <NewChannel
    {server}
    onclose={() => (creating = false)}
    oncreated={async () => {
      // Se añade al final de la lista, que puede no caber entera.
      await tick();
      channelList?.lastElementChild?.scrollIntoView({ block: 'nearest' });
    }}
  />
{/if}

<style>
  .layout {
    display: grid;
    grid-template-columns: 148px minmax(0, 1fr);
    gap: var(--s-5);
    /* Alto fijo, como en Ajustes: no salta al cambiar de sección. */
    height: min(580px, calc(100dvh - 200px));
  }
  .nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .nav button {
    height: var(--row);
    padding: 0 var(--s-3);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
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
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .content {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    min-width: 0;
    min-height: 0;
    overflow-y: auto;
    /* Sitio para el anillo de foco y la barra de desplazamiento. */
    padding: 2px var(--s-2) 2px 2px;
  }
  @media (max-width: 600px) {
    .layout {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: auto minmax(0, 1fr);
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

  .file-limit {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    margin-top: var(--s-5);
    padding-top: var(--s-5);
    border-top: 1px solid var(--line-strong);
  }
  .file-limit select {
    max-width: 240px;
  }
  .old-clients {
    padding-left: var(--s-3);
    border-left: 2px solid var(--warning);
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
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    background: var(--n-3);
    color: var(--n-8);
    font-size: var(--t-xl);
    font-weight: var(--w-strong);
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
    border: 1px solid var(--line);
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
    font-weight: var(--w-medium);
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
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--n-1);
  }
  .rows li.none {
    justify-content: center;
    border-color: transparent;
    background: none;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .people li {
    flex-wrap: wrap;
    padding-left: var(--s-3);
    gap: var(--s-3);
  }
  .people li.open {
    padding-bottom: var(--s-3);
    border-color: var(--line-strong);
    background: var(--n-0);
  }
  .who {
    flex: 1;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    min-width: 0;
    min-height: 40px;
  }
  .tools {
    flex: none;
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .tool {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2);
  }
  .tool-label {
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .grow {
    flex: 1;
  }
  .at {
    margin-left: var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: 400;
  }
  form.tool {
    flex-direction: row;
  }
  .input.fix {
    flex: 1;
    min-width: 120px;
    height: 28px;
    font-size: var(--t-xs);
  }
  .role.muted {
    color: var(--danger);
  }
  .btn.small {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
  }
  .sub {
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .host-ask {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    padding: var(--s-4);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
  }
  .host-ask ul,
  .host-ask p {
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-sm);
    line-height: 1.5;
  }
  .host-ask ul {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    padding-left: var(--s-4);
  }
  .host-actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .host-card {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-1);
  }
  .host-icon {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: var(--r-sm);
    border: 1px solid var(--line);
    background: var(--n-3);
    color: var(--n-7);
  }
  .host-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .host-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: var(--w-strong);
  }
  .host-state {
    display: flex;
    align-items: center;
    gap: var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .host-state .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--n-5);
  }
  .host-state.on .dot {
    background: var(--success);
  }
  .doom {
    padding: var(--s-4);
    border: 1px solid color-mix(in srgb, var(--danger) 45%, transparent);
    border-radius: var(--r-md);
  }
  .doom p {
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .role {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .btn.small {
    flex: none;
  }
  .search {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control);
    padding: 0 var(--s-3);
    transition: border-color var(--fast);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--n-0);
    color: var(--n-6);
  }
  .search:focus-within {
    border-color: var(--line-focus);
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
    font-weight: var(--w-strong);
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
    font-weight: var(--w-medium);
  }
  .voided .terms {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--n-6);
  }
  .voided .tag {
    padding: 1px var(--s-2);
    border-radius: var(--r-full);
    background: var(--danger-soft);
    color: var(--danger);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
  }
  .meta {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .empty {
    margin: 0;
    padding: var(--s-5) var(--s-4);
    border: 1px dashed var(--line-strong);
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
    height: var(--control);
  }
  .add {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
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
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-0);
    text-align: left;
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .switch-row:hover:not(:disabled) {
    background: var(--n-1);
    border-color: var(--line-strong);
  }
  .switch-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .switch-title {
    font-weight: var(--w-strong);
  }
  .switch-hint {
    color: var(--n-6);
    font-size: var(--t-xs);
  }

  .levels {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .level {
    display: flex;
    align-items: flex-start;
    gap: var(--s-3);
    width: 100%;
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-0);
    text-align: left;
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .level:hover:not(:disabled) {
    background: var(--n-1);
  }
  .level[aria-checked='true'] {
    border-color: var(--line-focus);
    background: var(--n-1);
  }
  .radio {
    flex: none;
    width: 16px;
    height: 16px;
    margin-top: 3px;
    border-radius: 50%;
    border: 2px solid var(--n-5);
  }
  .radio.on {
    border-color: var(--n-8);
    background: radial-gradient(circle, var(--n-8) 0 4px, transparent 5px);
  }
  .leave {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid var(--line-strong);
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
