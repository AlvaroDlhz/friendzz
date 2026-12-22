<script lang="ts">
  // Inicio: lo que hay por leer, quién está conectado o hablando y las
  // conversaciones recientes. Es lo primero que se ve al abrir la app.
  import { t, tn } from '../lib/i18n.svelte';
  import { call, channelIcon, type Channel, type InboxEntry, type Member, type Player, type Preview } from '../lib/api';
  import { formatDay, formatTime, playingFor, playingLabel, sameDay } from '../lib/format';
  import { app, message as errorText } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import FirstSteps from './FirstSteps.svelte';
  import PhoneNote from './PhoneNote.svelte';
  import { tablet } from '../lib/tablet.svelte';
  import SyncCard from './SyncCard.svelte';
  import { READY } from '../lib/ready';
  import Icon from './Icon.svelte';

  /** Conversaciones recientes que se enseñan como mucho. */
  const MAX_RECENT = 6;

  const contactByChat = $derived(new Map(app.contacts.map((c) => [c.chat, c])));
  const contactById = $derived(new Map(app.contacts.map((c) => [c.id, c])));
  const serverById = $derived(new Map(app.servers.map((s) => [s.id, s])));

  const byRecent = (a: InboxEntry, b: InboxEntry) => (b.last?.ts ?? 0) - (a.last?.ts ?? 0);

  /** Chats y canales con algo por leer; de un servidor silenciado no se avisa. */
  const pending = $derived(
    app.inbox
      .filter((e) => {
        const key = e.channel ? `${e.chat}:${e.channel}` : e.chat;
        if ((app.unread[key] ?? 0) === 0) return false;
        if (!e.channel) return contactByChat.has(e.chat);
        const server = serverById.get(e.chat);
        // De uno silenciado solo cuenta que me mencionen.
        return !!server && (!server.muted || (app.pings[key] ?? 0) > 0);
      })
      .sort(byRecent),
  );
  /** Servidores donde otro tenía mi @ antes: allí se me ve con una marca. */
  const clashes = $derived(app.servers.filter((s) => s.handleClash));

  function changeHandle() {
    app.settingsSection = 'profile';
    app.dialog = 'settings';
  }

  const pendingCount = $derived(
    pending.reduce((sum, e) => sum + (app.unread[e.channel ? `${e.chat}:${e.channel}` : e.chat] ?? 0), 0),
  );

  const online = $derived(app.contacts.filter((c) => c.online));

  /** Conversaciones directas ya leídas, de la más reciente a la más antigua. */
  const recent = $derived(
    app.inbox
      .filter(
        (e) =>
          !e.channel &&
          e.last &&
          !pending.includes(e) &&
          (e.chat === app.notesChat || contactByChat.has(e.chat)),
      )
      .sort(byRecent)
      .slice(0, MAX_RECENT),
  );

  // ── Voz ─────────────────────────────────────────────────────────────

  /** Caras que caben en una fila antes de resumir el resto en «+3». */
  const MAX_FACES = 5;

  interface Face {
    id: string;
    name: string;
    muted?: boolean;
  }
  interface Room {
    server: string;
    channel: string;
    people: { id: string; muted: boolean }[];
    /** Hay algún contacto mío dentro. */
    friends: boolean;
  }

  /** Canales de voz de mis servidores con alguien dentro; primero, los que
   * tienen a algún contacto. */
  const rooms = $derived.by(() => {
    const map = new Map<string, Room>();
    for (const p of app.voice.participants) {
      if (!serverById.has(p.server)) continue;
      const key = `${p.server}:${p.channel}`;
      let room = map.get(key);
      if (!room) {
        map.set(key, (room = { server: p.server, channel: p.channel, people: [], friends: false }));
      }
      room.people.push({ id: p.id, muted: p.muted || p.deafened });
      if (contactById.has(p.id)) room.friends = true;
    }
    return [...map.values()].sort((a, b) => Number(b.friends) - Number(a.friends));
  });

  /** A qué se juega en una sala: el juego que más gente de ella tiene abierto. */
  function roomGame(room: Room): string {
    const count = new Map<string, number>();
    for (const p of room.people) {
      const game = p.id === app.me?.id ? app.me.activity?.name : playerById.get(p.id)?.game;
      if (game) count.set(game, (count.get(game) ?? 0) + 1);
    }
    let best = '';
    for (const [game, n] of count) if (n > (count.get(best) ?? 0)) best = game;
    return best;
  }

  /** Canales y miembros de los servidores con gente hablando, para nombrarlos. */
  let details = $state<Record<string, { channels: Channel[]; members: Member[] }>>({});
  const roomServers = $derived([...new Set(rooms.map((r) => r.server))].sort().join(','));
  $effect(() => {
    for (const server of roomServers ? roomServers.split(',') : []) {
      Promise.all([
        call<Channel[]>('channels', { server }),
        call<Member[]>('members', { server }),
      ]).then(
        ([channels, members]) => {
          details[server] = { channels, members };
          // Para dibujar la cara de quien no es contacto mío.
          for (const m of members) if (m.avatar) app.extraAvatars[m.id] = m.avatar;
        },
        // Sin nombres se enseña igual, con lo que se sepa.
        () => {},
      );
    }
  });

  function channelName(server: string, channel: string): string {
    return details[server]?.channels.find((c) => c.id === channel)?.name ?? t('Canal de voz');
  }
  function channelKind(server: string, channel: string) {
    return details[server]?.channels.find((c) => c.id === channel)?.kind ?? 'voice';
  }
  function personName(server: string, id: string): string {
    if (id === app.me?.id) return app.me.name;
    return (
      contactById.get(id)?.name ??
      details[server]?.members.find((m) => m.id === id)?.name ??
      t('Alguien')
    );
  }
  function join(server: string, channel: string) {
    app
      .joinVoiceIn(server, channel, channelName(server, channel), channelKind(server, channel))
      .catch((e) => app.notify(errorText(e), 'error'));
  }

  // ── Juegos ──────────────────────────────────────────────────────────

  const playerById = $derived(new Map(app.players.map((p) => [p.id, p])));

  /** Quién juega ahora, agrupado por juego; primero, el que más gente reúne. */
  const games = $derived.by(() => {
    const map = new Map<string, Player[]>();
    for (const p of app.players) {
      const list = map.get(p.game);
      if (list) list.push(p);
      else map.set(p.game, [p]);
    }
    return [...map.entries()]
      .map(([name, people]) => ({ name, people, since: Math.min(...people.map((p) => p.since)) }))
      .sort((a, b) => b.people.length - a.people.length || a.since - b.since);
  });

  /** El juego cuya lista de gente está desplegada. */
  let openGame = $state<string | null>(null);
  let busy = $state(false);

  // «Desde hace…» avanza aunque no llegue nada nuevo.
  let now = $state(Date.now());
  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(timer);
  });

  /** La sala de voz donde está alguien, si no es en la que ya estoy yo. */
  function roomOf(id: string): Room | undefined {
    const room = rooms.find((r) => r.people.some((p) => p.id === id));
    const mine = app.voice.current;
    return room && !(mine?.server === room.server && mine.channel === room.channel) ? room : undefined;
  }

  async function write(player: Player) {
    if (busy) return;
    busy = true;
    try {
      if (player.chat) await app.openDm(player.chat);
      else await app.addPerson(player.id);
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }

  // ── Primeros pasos ──────────────────────────────────────────────────

  const stepsKey = $derived(`friendzz.steps.hidden.${app.me?.id ?? ''}`);
  let stepsHidden = $state(false);
  $effect(() => {
    try {
      stepsHidden = localStorage.getItem(stepsKey) === '1';
    } catch {
      stepsHidden = false;
    }
  });
  const stepsLeft = $derived(
    app.contacts.length === 0 || !app.hasServers || !(app.me?.avatar || app.me?.handleSet),
  );
  function hideSteps() {
    stepsHidden = true;
    try {
      localStorage.setItem(stepsKey, '1');
    } catch {
      // Sin dónde guardarlo, vuelve a salir la próxima vez.
    }
  }

  // ── Textos ──────────────────────────────────────────────────────────

  function when(ts: number): string {
    return sameDay(ts, Date.now()) ? formatTime(ts) : formatDay(ts);
  }

  /** Lo que se lee de un mensaje en una línea. */
  function body(last: Preview): string {
    if (last.attachment === 'poll') return t('Encuesta: {text}', { text: last.text });
    if (last.text) return last.text;
    switch (last.attachment) {
      case 'image':
        return t('Imagen');
      case 'video':
        return t('Vídeo');
      case 'gif':
        return 'GIF';
      case 'sticker':
        return t('Sticker');
      default:
        return t('Archivo');
    }
  }
  /** La línea con quién lo dijo, cuando no se sobreentiende. */
  function line(entry: InboxEntry): string {
    const last = entry.last;
    if (!last) return '';
    if (last.mine && entry.chat !== app.notesChat) return t('Tú: {text}', { text: body(last) });
    if (entry.channel) return t('{name}: {text}', { name: last.authorName, text: body(last) });
    return body(last);
  }

  function openDm(chat: string) {
    app.openDm(chat).catch((e) => app.notify(errorText(e), 'error'));
  }
  function open(entry: InboxEntry) {
    const going = entry.channel
      ? app.openServerChannel(entry.chat, entry.channel)
      : app.openDm(entry.chat);
    going.catch((e) => app.notify(errorText(e), 'error'));
  }
</script>

{#snippet faces(people: Face[])}
  <span class="faces">
    {#each people.slice(0, MAX_FACES) as p (p.id)}
      <span class="face" class:speaking={app.speaking[p.id]} title={p.name}>
        <Avatar id={p.id} name={p.name} size={28} />
        {#if p.muted}
          <span class="muted" title={t('Con el micrófono apagado')}><Icon name="micOff" size={10} /></span>
        {/if}
      </span>
    {/each}
    {#if people.length > MAX_FACES}
      <span class="more" title={people.slice(MAX_FACES).map((p) => p.name).join(', ')}>
        +{people.length - MAX_FACES}
      </span>
    {/if}
  </span>
{/snippet}

<!-- Sigue la línea que cruza las otras dos columnas. -->
{#snippet topbar()}
  <div class="topbar"><Icon name="home" size={20} /> {t('Inicio')}</div>
{/snippet}

{#if app.contacts.length === 0 && !app.hasServers && recent.length === 0}
  <main class="home">
    {@render topbar()}
    <div class="scroll">
    <div class="page welcome">
      <div class="hello">
        <h1>{t('Hola, {name}', { name: app.me?.name ?? '' })}</h1>
        <p class="hint">
          {t(
            'Aquí no hay servidor central: los mensajes van directamente entre los equipos de quienes hablan.',
          )}
        </p>
      </div>
      <FirstSteps />
      {#if tablet.phone}<PhoneNote />{/if}
    </div>
    </div>
  </main>
{:else}
  <main class="home">
    {@render topbar()}
    <div class="scroll">
    <div class="page">
      <header>
        <div class="hello">
          <h1>{t('Hola, {name}', { name: app.me?.name ?? '' })}</h1>
          <p class="hint">
            {pendingCount > 0
              ? tn(pendingCount, 'Tienes {n} mensaje por leer.', 'Tienes {n} mensajes por leer.')
              : t('Estás al día: no tienes mensajes por leer.')}
          </p>
        </div>
        <div class="actions">
          <button class="btn quiet" onclick={() => (app.dialog = 'contact')}>
            <Icon name="userPlus" size={16} /> {t('Añadir contacto')}
          </button>
          <button class="btn quiet" onclick={() => (app.dialog = 'server')}>
            <Icon name="plus" size={16} /> {t('Añadir servidor')}
          </button>
        </div>
      </header>

      {#if tablet.phone}<PhoneNote />{/if}
      {#if READY.devices}<SyncCard />{/if}

      {#if stepsLeft && !stepsHidden}
        <FirstSteps compact onhide={hideSteps} />
      {/if}

      {#if clashes.length > 0}
        <section aria-labelledby="home-notices">
          <h2 id="home-notices">{t('Avisos')}</h2>
          <ul class="card">
            {#each clashes as server (server.id)}
              <li class="notice">
                <Avatar id={server.id} name={server.name} size={40} image={server.icon} />
                <span class="text">
                  <span class="title">{t('Tu @ está repetido en {name}', { name: server.name })}</span>
                  <span class="preview wrap">
                    {t(
                      'Otra persona lo tenía antes. Allí se te ve como @{handle} hasta que elijas otro o el dueño te ponga uno.',
                      { handle: server.handle },
                    )}
                  </span>
                </span>
                <button class="btn quiet" onclick={changeHandle}>{t('Cambiar mi @')}</button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if pending.length > 0}
        <section aria-labelledby="home-pending">
          <h2 id="home-pending">{t('Por leer')}</h2>
          <ul class="card">
            {#each pending as entry (entry.chat + (entry.channel ?? ''))}
              {@const contact = entry.channel ? undefined : contactByChat.get(entry.chat)}
              {@const server = entry.channel ? serverById.get(entry.chat) : undefined}
              {@const key = entry.channel ? `${entry.chat}:${entry.channel}` : entry.chat}
              {@const count = app.unread[key] ?? 0}
              <li>
                <button class="row" onclick={() => open(entry)}>
                  {#if contact}
                    <Avatar id={contact.id} name={contact.name} size={40} status={contact.status} />
                  {:else if server}
                    <Avatar id={server.id} name={server.name} size={40} image={server.icon} />
                  {/if}
                  <span class="text">
                    <span class="top">
                      <span class="title">
                        {#if contact}
                          {contact.name}
                        {:else if server}
                          <span class="channel">#{entry.channelName ?? ''}</span>
                          <span class="in">{server.name}</span>
                        {/if}
                      </span>
                      {#if contact?.isNew}<span class="tag">{t('Nuevo contacto')}</span>{/if}
                      {#if (app.pings[key] ?? 0) > 0}<span class="tag">{t('Te mencionan')}</span>{/if}
                    </span>
                    <span class="preview">{line(entry)}</span>
                  </span>
                  <span class="meta">
                    {#if entry.last}<time>{when(entry.last.ts)}</time>{/if}
                    <span class="count">{count > 99 ? '99+' : count}</span>
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if rooms.length > 0}
        <section aria-labelledby="home-voice">
          <h2 id="home-voice">{t('En voz ahora')}</h2>
          <ul class="card">
            {#each rooms as room (room.server + room.channel)}
              {@const here =
                app.voice.current?.server === room.server && app.voice.current.channel === room.channel}
              {@const game = roomGame(room)}
              <li class="room">
                <span class="mark">
                  <Icon name={channelIcon(channelKind(room.server, room.channel))} size={20} />
                </span>
                <span class="text">
                  <span class="title">
                    <span class="channel">{channelName(room.server, room.channel)}</span>
                    <span class="in">{serverById.get(room.server)?.name ?? ''}</span>
                  </span>
                  <span class="preview">
                    {game
                      ? t('Jugando a {game}', { game })
                      : tn(room.people.length, '{n} persona', '{n} personas')}
                  </span>
                </span>
                {@render faces(
                  room.people.map((p) => ({ ...p, name: personName(room.server, p.id) })),
                )}
                {#if here}
                  <span class="here">{t('Estás aquí')}</span>
                {:else}
                  <button class="btn quiet" onclick={() => join(room.server, room.channel)}>
                    {t('Entrar')}
                  </button>
                {/if}
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if games.length > 0}
        <section aria-labelledby="home-games">
          <h2 id="home-games">{t('Jugando ahora')}</h2>
          <ul class="card">
            {#each games as game (game.name)}
              {@const open = openGame === game.name}
              <li>
                <button
                  class="row"
                  aria-expanded={open}
                  onclick={() => (openGame = open ? null : game.name)}
                >
                  <span class="mark"><Icon name="gamepad" size={20} /></span>
                  <span class="text">
                    <span class="title">{game.name}</span>
                    <span class="preview">
                      {game.people.map((p) => p.name).join(', ')} ·
                      {playingFor({ name: game.name, since: game.since }, now)}
                    </span>
                  </span>
                  {@render faces(game.people)}
                  <span class="chevron" class:open><Icon name="chevronDown" size={16} /></span>
                </button>
                {#if open}
                  <ul class="players">
                    {#each game.people as player (player.id)}
                      {@const room = roomOf(player.id)}
                      <li>
                        <Avatar id={player.id} name={player.name} size={32} />
                        <span class="text">
                          <span class="title">{player.name}</span>
                          <span class="preview">
                            {playingFor({ name: player.game, since: player.since }, now)}{#if !player.chat && player.servers.length > 0}
                              · {t('de {name}', { name: player.servers[0] })}{/if}
                          </span>
                        </span>
                        {#if room}
                          <button class="btn quiet" onclick={() => join(room.server, room.channel)}>
                            <Icon name="volume" size={14} />
                            {t('Entrar en {name}', { name: channelName(room.server, room.channel) })}
                          </button>
                        {/if}
                        <button class="btn quiet" onclick={() => write(player)} disabled={busy}>
                          {#if player.chat}
                            <Icon name="message" size={14} /> {t('Enviar mensaje')}
                          {:else}
                            <Icon name="userPlus" size={14} /> {t('Añadir contacto')}
                          {/if}
                        </button>
                      </li>
                    {/each}
                  </ul>
                {/if}
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if app.contacts.length > 0}
        <section aria-labelledby="home-online">
          <h2 id="home-online">
            {t('Conectados ahora')}{#if online.length > 0}<span class="n">{online.length}</span>{/if}
          </h2>
          {#if online.length === 0}
            <p class="none">{t('Ninguno de tus contactos está conectado.')}</p>
          {:else}
            <ul class="people">
              {#each online as contact (contact.id)}
                <li>
                  <button class="person" onclick={() => openDm(contact.chat)}>
                    <Avatar id={contact.id} name={contact.name} size={32} status={contact.status} />
                    <span class="text">
                      <span class="title">{contact.name}</span>
                      {#if contact.activity && !playerById.has(contact.id)}
                        <span class="preview" title={playingLabel(contact.activity)}>
                          {playingLabel(contact.activity)}
                        </span>
                      {:else if contact.statusText}
                        <span class="preview" title={contact.statusText}>{contact.statusText}</span>
                      {/if}
                    </span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/if}

      {#if recent.length > 0}
        <section aria-labelledby="home-recent">
          <h2 id="home-recent">{t('Conversaciones recientes')}</h2>
          <ul class="card">
            {#each recent as entry (entry.chat)}
              {@const contact = contactByChat.get(entry.chat)}
              <li>
                <button class="row" onclick={() => open(entry)}>
                  {#if contact}
                    <Avatar id={contact.id} name={contact.name} size={40} status={contact.status} />
                  {:else}
                    <span class="mark"><Icon name="notes" size={20} /></span>
                  {/if}
                  <span class="text">
                    <span class="title">{contact ? contact.name : t('Notas privadas')}</span>
                    <span class="preview">{line(entry)}</span>
                  </span>
                  <span class="meta">
                    {#if entry.last}<time>{when(entry.last.ts)}</time>{/if}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    </div>
    </div>
  </main>
{/if}

<style>
  .page.welcome {
    max-width: 560px;
  }
  .welcome .hint {
    max-width: 52ch;
    line-height: 1.5;
  }
  h1 {
    font-size: var(--t-xl);
  }
  .home {
    flex: 1;
    min-width: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .topbar {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: var(--top-h);
    padding: 0 var(--s-4);
    border-bottom: 1px solid var(--line);
    color: var(--n-8);
    font-size: var(--t-md);
    font-weight: var(--w-strong);
  }
  .topbar :global(svg) {
    color: var(--n-6);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }
  .page {
    max-width: 720px;
    margin: 0 auto;
    padding: var(--s-7) var(--s-5) var(--s-6);
    display: flex;
    flex-direction: column;
    gap: var(--s-6);
    animation: fade-in var(--enter-slow);
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--s-4);
  }
  .hello {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    min-width: 0;
  }
  .hello .hint {
    font-size: var(--t-sm);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }
  section {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  h2 {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--n-6);
  }
  h2 .n {
    color: var(--n-6);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .card {
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    overflow: hidden;
  }
  .card li + li {
    border-top: 1px solid var(--line);
  }
  .row,
  .room {
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3) var(--s-4);
    text-align: left;
  }
  .row {
    transition: background var(--fast);
  }
  .row:hover {
    background: var(--n-2);
  }
  .mark {
    flex: none;
    width: 40px;
    height: 40px;
    display: grid;
    place-items: center;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-3);
    color: var(--n-6);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
  }
  .title {
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: var(--s-2);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .channel {
    flex: none;
    max-width: 60%;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .in {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: 400;
  }
  .preview {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .notice {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
  }
  .notice .btn {
    flex: none;
  }
  .preview.wrap {
    white-space: normal;
  }
  .tag {
    flex: none;
    padding: 1px var(--s-2);
    border-radius: var(--r-full);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .meta {
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .count {
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    display: grid;
    place-items: center;
    border-radius: var(--r-xs);
    background: var(--accent);
    color: var(--on-accent);
    font-weight: var(--w-strong);
  }
  .faces {
    flex: none;
    display: flex;
    align-items: center;
    padding-left: 6px;
  }
  .face {
    position: relative;
    display: flex;
    margin-left: -6px;
    border-radius: var(--r-sm);
    box-shadow: 0 0 0 2px var(--panel);
    transition: box-shadow var(--fast);
  }
  .face.speaking {
    z-index: 1;
    box-shadow: 0 0 0 2px var(--success);
  }
  .muted {
    position: absolute;
    right: -4px;
    bottom: -4px;
    width: 16px;
    height: 16px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--n-2);
    color: var(--danger);
  }
  .more {
    margin-left: var(--s-2);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .chevron {
    flex: none;
    display: grid;
    color: var(--n-6);
    transition: transform var(--fast);
  }
  .chevron.open {
    transform: rotate(180deg);
  }
  .players {
    padding: 0 var(--s-4) var(--s-2);
  }
  .card .players li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) 0;
    border-top: 1px solid var(--line);
  }
  .players .btn {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }
  .players .preview {
    font-size: var(--t-xs);
  }
  .here {
    flex: none;
    color: var(--accent);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
  }
  .none {
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .people {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    gap: var(--s-2);
  }
  .person {
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    text-align: left;
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .person:hover {
    background: var(--n-2);
    border-color: var(--line-strong);
  }
  .person .preview {
    font-size: var(--t-xs);
  }
</style>
