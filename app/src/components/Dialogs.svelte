<script lang="ts">
  import VideoProbe from './VideoProbe.svelte';
  import { tick, untrack } from 'svelte';
  import {
    call,
    type AudioDevices,
    type Cameras,
    type Invite,
    type OwnStatus,
    type Security,
  } from '../lib/api';
  import Icon from './Icon.svelte';
  import { updates } from '../lib/update.svelte';
  import { statusLabel } from '../lib/format';
  import { app, message as errorText } from '../lib/state.svelte';
  import CodeBox from './CodeBox.svelte';
  import Modal from './Modal.svelte';
  import PhotoPicker from './PhotoPicker.svelte';
  import ServerSettings from './ServerSettings.svelte';

  let value = $state('');
  let phrase = $state('');
  let error = $state('');
  let busy = $state(false);
  let code = $state<string | null>(null);
  let serverTab = $state<'join' | 'create'>('create');
  let security = $state<Security | null>(null);
  let channelKind = $state<'text' | 'voice'>('text');
  let audio = $state<AudioDevices | null>(null);
  let cameras = $state<Cameras | null>(null);
  let testing = $state(false);

  // Cada vez que se abre un diálogo se parte de cero.
  $effect(() => {
    const dialog = app.dialog;
    value = untrack(() =>
      dialog === 'profile' ? (app.me?.name ?? '') : '',
    );
    phrase = untrack(() => app.me?.statusText ?? '');
    error = '';
    busy = false;
    code = null;
    channelKind = 'text';
    if (dialog === 'contact' || dialog === 'profile') {
      call<string>('friendCode').then(
        (c) => (code = c),
        (e) => (error = errorText(e)),
      );
    } else if (dialog === 'settings') {
      call<Security>('security').then(
        (sec) => (security = sec),
        (e) => (error = errorText(e)),
      );
      call<AudioDevices>('audioDevices').then(
        (devices) => (audio = devices),
        () => (audio = null),
      );
      loadCameras();
      // Al cerrar Ajustes se suelta el micrófono.
      return () => {
        if (untrack(() => testing)) {
          testing = false;
          void call('micTest', { on: false }).catch(() => {});
        }
      };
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

  async function toggleRelayOnly() {
    if (!security || busy) return;
    busy = true;
    error = '';
    try {
      await call('setRelayOnly', { on: !security.relayOnly });
      security = await call<Security>('security');
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function toggleLinkPreviews() {
    if (!security || busy) return;
    busy = true;
    error = '';
    try {
      await call('setLinkPreviews', { on: !security.linkPreviews });
      security = await call<Security>('security');
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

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

  const addContact = () =>
    run(async () => {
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

  async function setDevice(which: 'input' | 'output', name: string) {
    if (!audio) return;
    const next = { ...audio, [which]: name || null };
    try {
      await call('setAudioDevices', { input: next.input, output: next.output });
      audio = next;
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  function loadCameras() {
    call<Cameras>('videoDevices').then(
      (found) => (cameras = found),
      () => (cameras = null),
    );
  }

  async function setCamera(name: string) {
    if (!cameras) return;
    try {
      await call('setVideoDevice', { device: name || null });
      cameras = { ...cameras, camera: name || null };
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  async function toggleMicTest() {
    try {
      await call('micTest', { on: !testing });
      testing = !testing;
      app.micLevel = 0;
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  const STATUSES: OwnStatus[] = ['online', 'away', 'dnd', 'invisible'];

  /** El estado se aplica al elegirlo; la frase guardada se conserva. */
  const pickStatus = (status: OwnStatus) =>
    run(async () => {
      if (app.me && app.me.status !== status) await app.setStatus(status, app.me.statusText);
    });

  const saveProfile = () =>
    run(async () => {
      if (!app.me) return;
      if (value.trim() !== app.me.name) await call('setName', { name: value.trim() });
      if (phrase.trim() !== app.me.statusText) await app.setStatus(app.me.status, phrase.trim());
      await app.refresh();
      phrase = phrase.trim();
      app.notify('Perfil actualizado');
    });

  function submit(action: () => void) {
    return (e: SubmitEvent) => {
      e.preventDefault();
      action();
    };
  }
</script>

{#if app.dialog === 'contact'}
  <Modal title="Añadir contacto" onclose={close}>
    <form onsubmit={submit(addContact)}>
      <div class="field">
        <label for="friend-code">Código de la otra persona</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="friend-code"
          class="input mono"
          bind:value
          placeholder="fzu_…"
          autocomplete="off"
          spellcheck="false"
          autofocus
        />
        {#if error}<p class="error">{error}</p>{/if}
      </div>
      <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
        Añadir contacto
      </button>
    </form>
    <hr />
    <CodeBox label="Tu código, para que te añadan a ti" {code} />
    <p class="hint">Basta con que uno de los dos añada al otro.</p>
  </Modal>
{:else if app.dialog === 'server'}
  <Modal title="Añadir un servidor" onclose={close}>
    <div class="tabs" role="tablist">
      <button
        role="tab"
        aria-selected={serverTab === 'create'}
        class:on={serverTab === 'create'}
        onclick={() => switchTab('create')}
      >
        Crear uno nuevo
      </button>
      <button
        role="tab"
        aria-selected={serverTab === 'join'}
        class:on={serverTab === 'join'}
        onclick={() => switchTab('join')}
      >
        Tengo una invitación
      </button>
    </div>
    {#if serverTab === 'create'}
      <form onsubmit={submit(createServer)}>
        <div class="field">
          <label for="server-name">Nombre del servidor</label>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="server-name"
            class="input"
            bind:value
            maxlength="64"
            placeholder="Los del viernes"
            autocomplete="off"
            autofocus
          />
          {#if error}<p class="error">{error}</p>{/if}
          <p class="hint">Se crea en tu equipo, con un canal #general. Luego podrás invitar gente.</p>
        </div>
        <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
          Crear servidor
        </button>
      </form>
    {:else}
      <form onsubmit={submit(joinServer)}>
        <div class="field">
          <label for="invite-code">Código de invitación</label>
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
          <p class="hint">Quien te invitó tiene que tener la app abierta para dejarte entrar.</p>
        </div>
        <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
          {#if busy}<span class="spinner"></span> Conectando…{:else}Unirme al servidor{/if}
        </button>
      </form>
    {/if}
  </Modal>
{:else if app.dialog === 'invite'}
  <Modal title="Invitar a {app.server?.name ?? ''}" onclose={close}>
    <CodeBox label="Código de invitación" {code} primary />
    {#if error}<p class="error">{error}</p>{/if}
    <p class="hint">
      Envíaselo a quien quieras invitar. La entrada pasa por tu equipo, así que tienes que tener
      la app abierta cuando lo use. Cualquiera que tenga el código puede entrar mientras la
      invitación siga activa.
    </p>
    <button
      class="btn quiet manage"
      onclick={() => {
        app.serverSection = 'invites';
        app.dialog = 'serverSettings';
      }}
    >
      Gestionar invitaciones
    </button>
  </Modal>
{:else if app.dialog === 'channel'}
  <Modal title="Crear canal" onclose={close}>
    <form onsubmit={submit(createChannel)}>
      <div class="field">
        <span class="label" id="kind-label">Tipo de canal</span>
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
              <strong>Texto</strong>
              <span>Mensajes, imágenes y archivos</span>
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
              <strong>Voz</strong>
              <span>Hablar en directo, hasta 8 personas</span>
            </span>
          </button>
        </div>
      </div>
      <div class="field">
        <label for="channel-name">Nombre del canal</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="channel-name"
          class="input"
          bind:value
          maxlength="64"
          placeholder={channelKind === 'voice' ? 'Sala de estar' : 'planes'}
          autocomplete="off"
          autofocus
        />
        {#if error}<p class="error">{error}</p>{/if}
      </div>
      <button class="btn primary" type="submit" disabled={!value.trim() || busy}>
        Crear canal
      </button>
    </form>
  </Modal>
{:else if app.dialog === 'profile'}
  <Modal title="Tu perfil" onclose={close}>
    <PhotoPicker
      label="Foto de perfil"
      id={app.me?.id ?? ''}
      name={app.me?.name ?? ''}
      image={app.me?.avatar ?? null}
      save={(data) => app.setAvatar(data)}
    />
    <div class="field">
      <span class="label" id="status-label">Estado</span>
      <div class="statuses" role="radiogroup" aria-labelledby="status-label">
        {#each STATUSES as status (status)}
          <button
            type="button"
            role="radio"
            aria-checked={app.me?.status === status}
            class:on={app.me?.status === status}
            disabled={busy}
            onclick={() => pickStatus(status)}
          >
            <span class="status-dot {status}"></span>
            {statusLabel(status)}
          </button>
        {/each}
      </div>
      {#if app.me?.status === 'invisible'}
        <p class="hint">Los demás te ven desconectado, pero sigues recibiendo mensajes.</p>
      {/if}
    </div>
    <form onsubmit={submit(saveProfile)}>
      <div class="field">
        <label for="my-phrase">Frase de estado</label>
        <input
          id="my-phrase"
          class="input"
          bind:value={phrase}
          maxlength="80"
          placeholder="En clase, jugando, de viaje…"
          autocomplete="off"
        />
      </div>
      <div class="field">
        <label for="my-name">Nombre</label>
        <input id="my-name" class="input" bind:value maxlength="64" autocomplete="off" />
        {#if error}<p class="error">{error}</p>{/if}
      </div>
      <button
        class="btn primary"
        type="submit"
        disabled={!value.trim() ||
          busy ||
          (value.trim() === app.me?.name && phrase.trim() === app.me?.statusText)}
      >
        Guardar cambios
      </button>
    </form>
    <hr />
    <CodeBox label="Tu código de contacto" {code} />
    <p class="hint">Compártelo con quien quieras que te añada.</p>
  </Modal>
{:else if app.dialog === 'settings'}
  <Modal title="Ajustes" onclose={close}>
    <div class="field">
      <span class="label">Identidad de este equipo</span>
      <code class="identity">{app.me?.id}</code>
      <p class="hint">
        Tu identidad es una clave guardada solo en este equipo. Si borras los datos de la app, no
        se puede recuperar.
      </p>
    </div>
    <div class="field">
      <span class="label">Voz</span>
      {#if audio}
        {@const devices = audio}
        <div class="device">
          <label for="mic">Micrófono</label>
          <select
            id="mic"
            class="input"
            value={devices.input ?? ''}
            onchange={(e) => setDevice('input', e.currentTarget.value)}
          >
            <option value="">Predeterminado del sistema</option>
            {#each devices.inputs as name (name)}<option value={name}>{name}</option>{/each}
            {#if devices.input && !devices.inputs.includes(devices.input)}
              <option value={devices.input}>{devices.input} (no conectado)</option>
            {/if}
          </select>
        </div>
        <div class="device">
          <label for="speakers">Altavoces o auriculares</label>
          <select
            id="speakers"
            class="input"
            value={devices.output ?? ''}
            onchange={(e) => setDevice('output', e.currentTarget.value)}
          >
            <option value="">Predeterminado del sistema</option>
            {#each devices.outputs as name (name)}<option value={name}>{name}</option>{/each}
            {#if devices.output && !devices.outputs.includes(devices.output)}
              <option value={devices.output}>{devices.output} (no conectado)</option>
            {/if}
          </select>
        </div>
        <div class="mic-test">
          <button class="btn quiet" onclick={toggleMicTest} disabled={!!app.voice.current}>
            {testing ? 'Terminar prueba' : 'Probar micrófono'}
          </button>
          <span
            class="meter"
            role="meter"
            aria-label="Nivel del micrófono"
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow={Math.round((testing ? app.micLevel : 0) * 100)}
          >
            <span class="meter-fill" style:width="{(testing ? app.micLevel : 0) * 100}%"></span>
          </span>
        </div>
        <p class="hint">
          {#if app.voice.current}
            Sal del canal de voz para probar el micrófono.
          {:else if testing}
            Habla: la barra debe moverse. Nadie te oye durante la prueba.
          {:else}
            Con altavoces puede oírse eco; con auriculares, no.
          {/if}
        </p>
      {:else}
        <p class="hint">Cargando…</p>
      {/if}
    </div>
    <div class="field">
      <span class="label">Vídeo</span>
      {#if cameras}
        {@const found = cameras}
        <div class="device">
          <label for="camera">Cámara</label>
          <div class="camera">
            <select
              id="camera"
              class="input"
              value={found.camera ?? ''}
              onchange={(e) => setCamera(e.currentTarget.value)}
              disabled={found.cameras.length === 0 && !found.camera}
            >
              <option value="">
                {found.cameras.length ? `La primera (${found.cameras[0]})` : 'Ninguna conectada'}
              </option>
              {#each found.cameras as name (name)}<option value={name}>{name}</option>{/each}
              {#if found.camera && !found.cameras.includes(found.camera)}
                <option value={found.camera}>{found.camera} (no conectada)</option>
              {/if}
            </select>
            <button class="btn quiet" onclick={loadCameras}>Buscar de nuevo</button>
          </div>
        </div>
        <p class="hint">
          {#if found.cameras.length === 0}
            Conecta una cámara y pulsa «Buscar de nuevo».
          {:else if found.camera && !found.cameras.includes(found.camera)}
            La cámara elegida no está conectada: mientras tanto se usa la primera.
          {:else}
            Si cambias de cámara durante una llamada, el vídeo sigue con la nueva.
          {/if}
        </p>
      {:else}
        <p class="hint">Cargando…</p>
      {/if}
    </div>
    <div class="field">
      <span class="label">Privacidad</span>
      {#if security}
        <button
          class="switch-row"
          role="switch"
          aria-checked={security.relayOnly}
          disabled={busy || !security.publicNetwork}
          onclick={toggleRelayOnly}
        >
          <span class="switch-text">
            <span class="switch-title">Ocultar mi dirección IP</span>
            <span class="switch-hint">
              Todo pasa por un servidor intermedio: tus contactos no ven tu IP, pero ese servidor
              sí, y la conexión es más lenta. Nadie más puede leer los mensajes.
            </span>
          </span>
          <span class="switch" class:on={security.relayOnly} aria-hidden="true"></span>
        </button>
        {#if !security.publicNetwork}
          <p class="hint">No disponible en la red local de pruebas.</p>
        {:else if security.relayOnly !== security.relayOnlyActive}
          <p class="notice">Reinicia friendzz para aplicar el cambio.</p>
        {/if}
        <button
          class="switch-row"
          role="switch"
          aria-checked={security.linkPreviews && !security.relayOnly}
          disabled={busy || security.relayOnly}
          onclick={toggleLinkPreviews}
        >
          <span class="switch-text">
            <span class="switch-title">Vista previa de los enlaces que envío</span>
            <span class="switch-hint">
              Al enviar un enlace, tu equipo visita esa página para sacar su título e imagen, y los
              adjunta cifrados al mensaje. Ese sitio ve tu IP; quien recibe el mensaje no visita
              nada.
            </span>
          </span>
          <span
            class="switch"
            class:on={security.linkPreviews && !security.relayOnly}
            aria-hidden="true"
          ></span>
        </button>
        {#if security.relayOnly}
          <p class="hint">Desactivada mientras ocultas tu dirección IP.</p>
        {/if}
        {#if error}<p class="error">{error}</p>{/if}
      {:else if error}
        <p class="error">{error}</p>
      {:else}
        <p class="hint">Cargando…</p>
      {/if}
    </div>
    {#if security}
      <div class="field">
        <span class="label">Cifrado</span>
        <ul class="facts">
          <li>
            <strong>Datos en este equipo</strong>
            {#if security.keyStore === 'keyring'}
              Cifrados. La clave está en el llavero del sistema.
            {:else if security.keyStore === 'file'}
              Cifrados. No hay llavero del sistema disponible, así que la clave está en un archivo
              junto a los datos: protege menos si alguien copia la carpeta entera.
            {:else}
              Sin cifrar.
            {/if}
          </li>
          <li>
            <strong>Mensajes</strong>
            Cifrados de extremo a extremo, con claves que rotan y protección frente a ordenadores
            cuánticos (X25519 + ML-KEM-768).
          </li>
          <li>
            <strong>Firmas</strong>
            Cada mensaje va firmado con Ed25519 y ML-DSA-65.
          </li>
        </ul>
        <p class="hint">Este diseño no ha sido auditado por terceros.</p>
      </div>
    {/if}
    <VideoProbe />
    {#if updates.current}
      <div class="field">
        <span class="label">Versión</span>
        <div class="version">
          <span>friendzz {updates.current}</span>
          {#if updates.enabled}
            {#if updates.available}
              <button class="btn primary" onclick={() => updates.install()} disabled={updates.installing}>
                {updates.installing ? 'Instalando…' : `Actualizar a ${updates.available.version}`}
              </button>
            {:else}
              <button class="btn quiet" onclick={() => updates.check(true)} disabled={updates.checking}>
                {updates.checking ? 'Buscando…' : 'Buscar actualizaciones'}
              </button>
            {/if}
          {/if}
        </div>
        {#if updates.error}
          <p class="error">{updates.error}</p>
        {:else if !updates.enabled}
          <p class="hint">
            Esta copia no se actualiza sola: solo lo hacen las versiones descargadas de la página
            del proyecto.
          </p>
        {:else if updates.available}
          <p class="hint">Se descarga, se comprueba su firma y friendzz se reinicia.</p>
        {:else if updates.upToDate}
          <p class="hint">Tienes la última versión.</p>
        {:else}
          <p class="hint">Se busca sola al abrir friendzz y cada pocas horas.</p>
        {/if}
      </div>
    {/if}
  </Modal>
{:else if app.dialog === 'serverSettings' && app.server !== undefined}
  <ServerSettings server={app.server} onclose={close} />
{/if}

<style>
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
    border-top: 1px solid var(--n-4);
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
    box-shadow: inset 0 0 0 1px var(--n-4);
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
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
    color: var(--accent);
  }
  .kind-text {
    display: flex;
    flex-direction: column;
    line-height: 1.35;
  }
  .kind-text strong {
    color: var(--n-8);
    font-weight: 600;
  }
  .kind-text span {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .device {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .device label {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .camera {
    display: flex;
    gap: var(--s-2);
  }
  .camera .input {
    flex: 1;
    min-width: 0;
  }
  .camera .btn {
    flex: none;
  }
  .mic-test {
    display: flex;
    align-items: center;
    gap: var(--s-3);
  }
  .mic-test .btn {
    flex: none;
  }
  .meter {
    flex: 1;
    height: 8px;
    border-radius: 4px;
    background: var(--n-0);
    overflow: hidden;
  }
  .meter-fill {
    display: block;
    height: 100%;
    border-radius: 4px;
    background: var(--accent);
    transition: width 80ms linear;
  }
  .version {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-3);
  }
  .version .btn {
    flex: none;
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
    background: var(--n-3);
  }
  .switch-row:disabled {
    opacity: 0.6;
    cursor: default;
  }
  .switch-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .switch-title {
    color: var(--n-8);
    font-weight: 500;
  }
  .switch-hint {
    color: var(--n-6);
    font-size: var(--t-xs);
    line-height: 1.5;
  }
  .switch {
    flex: none;
    position: relative;
    width: 36px;
    height: 20px;
    border-radius: 10px;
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
    background: var(--n-0);
  }
  .notice {
    margin: 0;
    color: var(--warning);
    font-size: var(--t-xs);
  }
  .facts {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    margin: 0;
    padding: 0;
    list-style: none;
    color: var(--n-6);
    font-size: var(--t-xs);
    line-height: 1.5;
  }
  .facts strong {
    display: block;
    color: var(--n-7);
    font-weight: 500;
  }
  .identity {
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-0);
    color: var(--n-6);
    font-family: var(--mono);
    font-size: var(--t-xs);
    overflow-wrap: anywhere;
    user-select: text;
  }
  .statuses {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--s-2);
  }
  .statuses button {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 36px;
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-0);
    box-shadow: inset 0 0 0 1px var(--n-4);
    color: var(--n-7);
    text-align: left;
    transition:
      background var(--fast),
      box-shadow var(--fast),
      color var(--fast);
  }
  .statuses button:hover:not(:disabled) {
    background: var(--n-3);
    color: var(--n-8);
  }
  .statuses button.on {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
    color: var(--n-8);
    font-weight: 600;
  }
  .mono {
    font-family: var(--mono);
    font-size: var(--t-xs);
  }
  .tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--s-1);
    padding: var(--s-1);
    background: var(--n-0);
    border-radius: var(--r-sm);
  }
  .tabs button {
    height: 32px;
    border-radius: 4px;
    color: var(--n-6);
    font-weight: 600;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tabs button:hover {
    color: var(--n-8);
  }
  .tabs button.on {
    background: var(--n-4);
    color: var(--n-8);
  }
</style>
