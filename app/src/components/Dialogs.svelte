<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { tick, untrack } from 'svelte';
  import { call, type Invite, type Person } from '../lib/api';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import { answerSaveCheck, saveCheck } from '../lib/files.svelte';
  import CodeBox from './CodeBox.svelte';
  import Modal from './Modal.svelte';
  import ServerSettings from './ServerSettings.svelte';
  import Settings from './Settings.svelte';

  let value = $state('');
  let error = $state('');
  let busy = $state(false);
  let code = $state<string | null>(null);
  let serverTab = $state<'join' | 'create'>('create');
  let channelKind = $state<'text' | 'voice'>('text');

  // Cada vez que se abre un diálogo se parte de cero.
  $effect(() => {
    const dialog = app.dialog;
    value = '';
    error = '';
    busy = false;
    code = null;
    channelKind = 'text';
    if (dialog === 'contact') {
      call<string>('friendCode').then(
        (c) => (code = c),
        (e) => (error = errorText(e)),
      );
    } else if (dialog === 'invite') {
      const server = untrack(() => app.server?.id);
      if (!server) return;
      // Se aprovecha una invitación mía sin límite de usos a la que le
      // quede más de un día; si no hay, se crea una para una semana.
      const day = 24 * 3600;
      call<Invite[]>('invites', { server })
        .then((mine) => {
          const reuse = mine.find(
            (i) => i.maxUses === null && (i.expires === null || i.expires > Date.now() + day * 1000),
          );
          return reuse?.code ?? call<string>('createInvite', { server, expiresIn: 7 * day });
        })
        .then(
          (c) => (code = c),
          (e) => (error = errorText(e)),
        );
    }
  });

  const close = () => (app.dialog = null);

  async function switchTab(tab: 'join' | 'create') {
    serverTab = tab;
    value = '';
    error = '';
    await tick();
    document.querySelector<HTMLInputElement>('dialog[open] .input')?.focus();
  }

  /** Ejecuta una acción mostrando el error dentro del propio diálogo. */
  async function run(action: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await action();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /** Lo escrito en «Añadir contacto» es un @ y no un código. */
  const byHandle = $derived(
    app.dialog === 'contact' && /^@?[a-z0-9_.]{1,20}(#[0-9a-f]{0,16})?$/i.test(value.trim()) &&
      !value.trim().startsWith('fzu'),
  );
  /** Gente de mis servidores con ese @; `null` mientras se busca. */
  let people = $state<Person[] | null>(null);

  $effect(() => {
    const query = value.trim();
    if (!byHandle) {
      people = null;
      return;
    }
    people = null;
    // Se espera a que deje de teclear para no buscar a cada letra.
    const timer = setTimeout(() => {
      call<Person[]>('findPeople', { text: query }).then(
        (found) => query === value.trim() && (people = found),
        (e) => (error = errorText(e)),
      );
    }, 200);
    return () => clearTimeout(timer);
  });

  const addPerson = (person: Person) =>
    run(async () => {
      await app.addPerson(person.id);
      close();
    });

  const addContact = () =>
    run(async () => {
      // Con un @, Intro añade a la única persona encontrada.
      if (byHandle) {
        if (people?.length === 1) {
          await app.addPerson(people[0].id);
          close();
        }
        return;
      }
      const peer = await call<string>('addContact', { code: value.trim() });
      await app.refresh();
      const contact = app.contacts.find((c) => c.id === peer);
      close();
      if (contact) await app.openDm(contact.chat);
    });

  const createServer = () =>
    run(async () => {
      const id = await call<string>('createServer', { name: value.trim() });
      await app.refresh();
      close();
      await app.openServer(id);
    });

  const joinServer = () =>
    run(async () => {
      const id = await call<string>('joinServer', { code: value.trim() });
      await app.refresh();
      close();
      await app.openServer(id);
    });

  const createChannel = () =>
    run(async () => {
      if (!app.server) return;
      const kind = channelKind;
      // Los canales de texto se escriben como etiquetas; los de voz, libres.
      const name = kind === 'text' ? value.trim().toLowerCase().replace(/\s+/g, '-') : value.trim();
      const id = await call<string>('createChannel', { server: app.server.id, name, kind });
      await app.refresh();
      close();
      if (kind === 'text') await app.openChannel(id);
    });

  function submit(action: () => void) {
    return (e: SubmitEvent) => {
      e.preventDefault();
      action();
    };
  }
</script>

{#if app.dialog === 'contact'}
  <Modal title={t('Añadir contacto')} onclose={close}>
    <form onsubmit={submit(addContact)}>
      <div class="field">
        <label for="friend-code">{t('Código o @ de la otra persona')}</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="friend-code"
          class="input mono"
          bind:value
          placeholder={t('fzu_… o @nombre')}
          autocomplete="off"
          spellcheck="false"
          autofocus
        />
        {#if error}<p class="error">{error}</p>{/if}
      </div>
      {#if byHandle}
        {#if people === null}
          <p class="hint"><span class="spinner"></span> {t('Buscando…')}</p>
        {:else if people.length === 0}
          <p class="hint">
            {t(
              'No compartes ningún servidor con nadie que tenga ese @. Pídele su código de contacto.',
            )}
          </p>
        {:else}
          <ul class="people">
            {#each people as person (person.id)}
              <li>
                <Avatar id={person.id} name={person.name} size={32} />
                <span class="person">
                  <strong>{person.name}</strong>
                  <span>@{person.handle} · {person.servers.join(', ')}</span>
                </span>
                <button class="btn quiet" type="button" onclick={() => addPerson(person)} disabled={busy}>
                  {person.isContact ? t('Abrir chat') : t('Añadir')}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      {:else}
        <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
          {t('Añadir contacto')}
        </button>
      {/if}
    </form>
    <hr />
    <CodeBox label={t('Tu código, para que te añadan a ti')} {code} />
    <p class="hint">
      {t(
        'Basta con que uno de los dos añada al otro. Por @ solo se encuentra a gente de tus servidores.',
      )}
    </p>
  </Modal>
{:else if app.dialog === 'server'}
  <Modal title={t('Añadir un servidor')} onclose={close}>
    <div class="tabs" role="tablist">
      <button
        role="tab"
        aria-selected={serverTab === 'create'}
        class:on={serverTab === 'create'}
        onclick={() => switchTab('create')}
      >
        {t('Crear uno nuevo')}
      </button>
      <button
        role="tab"
        aria-selected={serverTab === 'join'}
        class:on={serverTab === 'join'}
        onclick={() => switchTab('join')}
      >
        {t('Tengo una invitación')}
      </button>
    </div>
    {#if serverTab === 'create'}
      <form onsubmit={submit(createServer)}>
        <div class="field">
          <label for="server-name">{t('Nombre del servidor')}</label>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="server-name"
            class="input"
            bind:value
            maxlength="64"
            placeholder={t('Los del viernes')}
            autocomplete="off"
            autofocus
          />
          {#if error}<p class="error">{error}</p>{/if}
          <p class="hint">
            {t('Se crea en tu equipo, con un canal #general. Luego podrás invitar gente.')}
          </p>
        </div>
        <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
          {t('Crear servidor')}
        </button>
      </form>
    {:else}
      <form onsubmit={submit(joinServer)}>
        <div class="field">
          <label for="invite-code">{t('Código de invitación')}</label>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="invite-code"
            class="input mono"
            bind:value
            placeholder="fzs_…"
            autocomplete="off"
            spellcheck="false"
            autofocus
          />
          {#if error}<p class="error">{error}</p>{/if}
          <p class="hint">
            {t('Quien te invitó tiene que tener la app abierta para dejarte entrar.')}
          </p>
        </div>
        <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
          {#if busy}<span class="spinner"></span> {t('Conectando…')}{:else}{t('Unirme al servidor')}{/if}
        </button>
      </form>
    {/if}
  </Modal>
{:else if app.dialog === 'invite'}
  <Modal title={t('Invitar a {name}', { name: app.server?.name ?? '' })} onclose={close}>
    <CodeBox label={t('Código de invitación')} {code} primary />
    {#if error}<p class="error">{error}</p>{/if}
    <p class="hint">
      {t(
        'Envíaselo a quien quieras invitar. La entrada pasa por tu equipo, así que tienes que tener la app abierta cuando lo use. Cualquiera que tenga el código puede entrar mientras la invitación siga activa.',
      )}
    </p>
    <button
      class="btn quiet manage"
      onclick={() => {
        app.serverSection = 'invites';
        app.dialog = 'serverSettings';
      }}
    >
      {t('Gestionar invitaciones')}
    </button>
  </Modal>
{:else if app.dialog === 'channel'}
  <Modal title={t('Crear canal')} onclose={close}>
    <form onsubmit={submit(createChannel)}>
      <div class="field">
        <span class="label" id="kind-label">{t('Tipo de canal')}</span>
        <div class="kinds" role="radiogroup" aria-labelledby="kind-label">
          <button
            type="button"
            role="radio"
            aria-checked={channelKind === 'text'}
            class:on={channelKind === 'text'}
            onclick={() => (channelKind = 'text')}
          >
            <Icon name="hash" size={20} />
            <span class="kind-text">
              <strong>{t('Texto')}</strong>
              <span>{t('Mensajes, imágenes y archivos')}</span>
            </span>
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={channelKind === 'voice'}
            class:on={channelKind === 'voice'}
            onclick={() => (channelKind = 'voice')}
          >
            <Icon name="volume" size={20} />
            <span class="kind-text">
              <strong>{t('Voz')}</strong>
              <span>{t('Hablar en directo, hasta 8 personas')}</span>
            </span>
          </button>
        </div>
      </div>
      <div class="field">
        <label for="channel-name">{t('Nombre del canal')}</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="channel-name"
          class="input"
          bind:value
          maxlength="64"
          placeholder={channelKind === 'voice' ? t('Sala de estar') : t('planes')}
          autocomplete="off"
          autofocus
        />
        {#if error}<p class="error">{error}</p>{/if}
      </div>
      <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
        {t('Crear canal')}
      </button>
    </form>
  </Modal>
{:else if app.dialog === 'screen'}
  <Modal title={t('Compartir pantalla')} onclose={close}>
    <p class="hint">{t('Elige qué pantalla verán los demás en la llamada.')}</p>
    <ul class="screens">
      {#each app.screens as screen, n (screen.name)}
        <li>
          <button
            disabled={busy}
            onclick={async () => {
              busy = true;
              error = '';
              try {
                await app.setScreen(true, screen.name);
                close();
              } catch (e) {
                error = errorText(e);
                busy = false;
              }
            }}
          >
            <Icon name="screenShare" size={20} />
            <span class="screen-name">
              {t('Pantalla {n}', { n: n + 1 })}
              {#if screen.primary}<span class="tag">{t('Principal')}</span>{/if}
            </span>
            <span class="hint">{screen.width} × {screen.height} · {screen.name}</span>
          </button>
        </li>
      {/each}
    </ul>
    {#if error}<p class="error">{error}</p>{/if}
  </Modal>
{:else if app.dialog === 'settings'}
  <Settings onclose={close} />
{:else if app.dialog === 'serverSettings' && app.server !== undefined}
  <ServerSettings server={app.server} onclose={close} />
{/if}

{#if saveCheck.file}
  <Modal title={t('¿Guardar este programa?')} onclose={() => answerSaveCheck(false)}>
    <div class="save-check">
      <p>
        {t(
          '«{name}» es un programa o un instalador: al abrirlo puede hacer cualquier cosa en tu equipo. Guárdalo solo si confías en quien lo envió y esperabas recibirlo.',
          { name: saveCheck.file.name },
        )}
      </p>
      <div class="actions">
        <button class="btn primary" onclick={() => answerSaveCheck(false)}>{t('No guardar')}</button>
        <button class="btn quiet" onclick={() => answerSaveCheck(true)}>
          {t('Guardar de todos modos')}
        </button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .screens {
    margin: var(--s-3) 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .screens button {
    width: 100%;
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    column-gap: var(--s-3);
    row-gap: 2px;
    align-items: center;
    padding: var(--s-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    text-align: left;
    color: var(--n-8);
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .screens button :global(svg) {
    grid-row: span 2;
    color: var(--n-6);
  }
  .screens button:hover:not(:disabled),
  .screens button:focus-visible {
    background: var(--n-3);
    border-color: var(--line-focus);
  }
  .screens button:disabled {
    opacity: 0.6;
  }
  .screen-name {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    font-weight: var(--w-strong);
  }
  .screens .tag {
    padding: 1px var(--s-2);
    border-radius: var(--r-full);
    border: 1px solid var(--line);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .screens .hint {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .save-check {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    max-width: 440px;
  }
  .save-check p {
    margin: 0;
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  .save-check .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .manage {
    align-self: flex-start;
  }
  form .btn {
    align-self: flex-end;
  }
  hr {
    width: 100%;
    margin: var(--s-2) 0;
    border: 0;
    border-top: 1px solid var(--line);
  }
  .kinds {
    display: grid;
    gap: var(--s-2);
  }
  .kinds button {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-0);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--n-6);
    text-align: left;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .kinds button:hover {
    background: var(--n-3);
  }
  .kinds button.on {
    background: var(--n-3);
    box-shadow: inset 0 0 0 1px var(--line-focus);
    color: var(--n-8);
  }
  .kind-text {
    display: flex;
    flex-direction: column;
    line-height: 1.35;
  }
  .kind-text strong {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .kind-text span {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .people {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 220px;
    overflow-y: auto;
  }
  .people li {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    min-height: 48px;
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    background: var(--n-1);
  }
  .person {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .person span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .people .btn {
    flex: none;
  }
  .mono {
    font-family: var(--mono);
    font-size: var(--t-xs);
  }
  .tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--s-1);
    padding: 3px;
    background: var(--n-0);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .tabs button {
    height: 28px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tabs button:hover {
    color: var(--n-8);
  }
  .tabs button.on {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
</style>
