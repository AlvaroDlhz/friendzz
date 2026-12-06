<script lang="ts">
  // Ajustes del programa, por secciones: lo de uno mismo, los aparatos de
  // voz y vídeo, la privacidad, la seguridad y la versión.
  import { untrack } from 'svelte';
  import {
    call,
    openLink,
    type AudioDevices,
    type Cameras,
    type OwnStatus,
    type Security,
  } from '../lib/api';
  import { statusLabel } from '../lib/format';
  import { app, message as errorText, type SettingsSection } from '../lib/state.svelte';
  import { updates } from '../lib/update.svelte';
  import CodeBox from './CodeBox.svelte';
  import Modal from './Modal.svelte';
  import PhotoPicker from './PhotoPicker.svelte';
  import VideoProbe from './VideoProbe.svelte';

  let { onclose }: { onclose: () => void } = $props();

  const PROJECT = 'https://github.com/AlvaroDlhz/friendzz';

  const sections: { id: SettingsSection; label: string }[] = [
    { id: 'profile', label: 'Perfil' },
    { id: 'media', label: 'Voz y vídeo' },
    { id: 'privacy', label: 'Privacidad' },
    { id: 'security', label: 'Seguridad' },
    { id: 'about', label: 'Acerca de' },
  ];
  const section = $derived(app.settingsSection);

  let busy = $state(false);

  // Lo que hay que pedir al programa. Si la petición falla se guarda el
  // motivo, para decirlo y dejar reintentar en vez de esperar sin fin.
  let code = $state<string | null>(null);
  let codeError = $state('');
  let audio = $state<AudioDevices | null>(null);
  let audioError = $state('');
  let cameras = $state<Cameras | null>(null);
  let camerasError = $state('');
  let security = $state<Security | null>(null);
  let securityError = $state('');

  function loadCode() {
    codeError = '';
    call<string>('friendCode').then(
      (c) => (code = c),
      (e) => (codeError = errorText(e)),
    );
  }
  function loadAudio() {
    audioError = '';
    call<AudioDevices>('audioDevices').then(
      (devices) => (audio = devices),
      (e) => (audioError = errorText(e)),
    );
  }
  function loadCameras() {
    camerasError = '';
    call<Cameras>('videoDevices').then(
      (found) => (cameras = found),
      (e) => (camerasError = errorText(e)),
    );
  }
  function loadSecurity() {
    securityError = '';
    call<Security>('security').then(
      (sec) => (security = sec),
      (e) => (securityError = errorText(e)),
    );
  }

  // Cada sección pide lo suyo al entrar en ella.
  $effect(() => {
    const current = section;
    untrack(() => {
      if (current === 'profile' && code === null) loadCode();
      if (current === 'media') {
        loadAudio();
        loadCameras();
      }
      if ((current === 'privacy' || current === 'security') && security === null) loadSecurity();
    });
    // Al salir de «Voz y vídeo», o al cerrar, se suelta el micrófono.
    return () => {
      if (current === 'media' && untrack(() => testing)) {
        testing = false;
        void call('micTest', { on: false }).catch(() => {});
      }
    };
  });

  // ── Perfil ────────────────────────────────────────────────────────────

  const STATUSES: OwnStatus[] = ['online', 'away', 'dnd', 'invisible'];

  let name = $state(untrack(() => app.me?.name ?? ''));
  let phrase = $state(untrack(() => app.me?.statusText ?? ''));
  let profileError = $state('');
  const profileChanged = $derived(
    name.trim() !== app.me?.name || phrase.trim() !== app.me?.statusText,
  );

  async function profile(action: () => Promise<void>) {
    if (busy) return;
    busy = true;
    profileError = '';
    try {
      await action();
    } catch (e) {
      profileError = errorText(e);
    } finally {
      busy = false;
    }
  }

  /** El estado se aplica al elegirlo; la frase guardada se conserva. */
  const pickStatus = (status: OwnStatus) =>
    profile(async () => {
      if (app.me && app.me.status !== status) await app.setStatus(status, app.me.statusText);
    });

  function saveProfile(e: SubmitEvent) {
    e.preventDefault();
    void profile(async () => {
      if (!app.me) return;
      if (name.trim() !== app.me.name) await call('setName', { name: name.trim() });
      if (phrase.trim() !== app.me.statusText) await app.setStatus(app.me.status, phrase.trim());
      await app.refresh();
      name = name.trim();
      phrase = phrase.trim();
      app.notify('Perfil actualizado');
    });
  }

  // ── Voz y vídeo ───────────────────────────────────────────────────────

  let testing = $state(false);

  async function setDevice(which: 'input' | 'output', device: string) {
    if (!audio) return;
    const next = { ...audio, [which]: device || null };
    try {
      await call('setAudioDevices', { input: next.input, output: next.output });
      audio = next;
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  async function setCamera(device: string) {
    if (!cameras) return;
    try {
      await call('setVideoDevice', { device: device || null });
      cameras = { ...cameras, camera: device || null };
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

  // ── Privacidad ────────────────────────────────────────────────────────

  async function toggle(cmd: 'setRelayOnly' | 'setLinkPreviews', on: boolean) {
    if (busy) return;
    busy = true;
    try {
      await call(cmd, { on });
      security = await call<Security>('security');
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }
</script>

{#snippet pending(error: string, retry: () => void)}
  {#if error}
    <div class="failed" role="alert">
      <span>No se pudo cargar: {error}</span>
      <button class="btn quiet" onclick={retry}>Reintentar</button>
    </div>
  {:else}
    <p class="hint"><span class="spinner"></span> Cargando…</p>
  {/if}
{/snippet}

<Modal title="Ajustes" {onclose} wide>
  <div class="layout">
    <div class="nav" role="tablist" aria-label="Secciones" aria-orientation="vertical">
      {#each sections as s (s.id)}
        <button
          role="tab"
          aria-selected={section === s.id}
          onclick={() => (app.settingsSection = s.id)}
        >
          {s.label}
        </button>
      {/each}
    </div>

    <div class="content" role="tabpanel">
      {#if section === 'profile'}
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
        <form onsubmit={saveProfile}>
          <div class="field">
            <label for="my-name">Nombre</label>
            <input id="my-name" class="input" bind:value={name} maxlength="64" autocomplete="off" />
          </div>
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
            {#if profileError}<p class="error">{profileError}</p>{/if}
          </div>
          <button class="btn primary" type="submit" disabled={!name.trim() || busy || !profileChanged}>
            Guardar cambios
          </button>
        </form>
        <hr />
        {#if codeError}
          {@render pending(codeError, loadCode)}
        {:else}
          <CodeBox label="Tu código de contacto" {code} />
          <p class="hint">Compártelo con quien quieras que te añada.</p>
        {/if}
      {:else if section === 'media'}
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
                {#each devices.inputs as device (device)}<option value={device}>{device}</option>{/each}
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
                {#each devices.outputs as device (device)}<option value={device}>{device}</option>{/each}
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
            {@render pending(audioError, loadAudio)}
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
                  {#each found.cameras as device (device)}<option value={device}>{device}</option>{/each}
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
            {@render pending(camerasError, loadCameras)}
          {/if}
        </div>
        <VideoProbe />
      {:else if section === 'privacy'}
        {#if security}
          {@const sec = security}
          <button
            class="switch-row"
            role="switch"
            aria-checked={sec.relayOnly}
            disabled={busy || !sec.publicNetwork}
            onclick={() => toggle('setRelayOnly', !sec.relayOnly)}
          >
            <span class="switch-text">
              <span class="switch-title">Ocultar mi dirección IP</span>
              <span class="switch-hint">
                Todo pasa por un servidor intermedio: tus contactos no ven tu IP, pero ese servidor
                sí, y la conexión es más lenta. Nadie más puede leer los mensajes.
              </span>
            </span>
            <span class="switch" class:on={sec.relayOnly} aria-hidden="true"></span>
          </button>
          {#if !sec.publicNetwork}
            <p class="hint">No disponible en la red local de pruebas.</p>
          {:else if sec.relayOnly !== sec.relayOnlyActive}
            <p class="notice">Reinicia friendzz para aplicar el cambio.</p>
          {/if}
          <button
            class="switch-row"
            role="switch"
            aria-checked={sec.linkPreviews && !sec.relayOnly}
            disabled={busy || sec.relayOnly}
            onclick={() => toggle('setLinkPreviews', !sec.linkPreviews)}
          >
            <span class="switch-text">
              <span class="switch-title">Vista previa de los enlaces que envío</span>
              <span class="switch-hint">
                Al enviar un enlace, tu equipo visita esa página para sacar su título e imagen, y
                los adjunta cifrados al mensaje. Ese sitio ve tu IP; quien recibe el mensaje no
                visita nada.
              </span>
            </span>
            <span class="switch" class:on={sec.linkPreviews && !sec.relayOnly} aria-hidden="true"
            ></span>
          </button>
          {#if sec.relayOnly}
            <p class="hint">Desactivada mientras ocultas tu dirección IP.</p>
          {/if}
        {:else}
          {@render pending(securityError, loadSecurity)}
        {/if}
      {:else if section === 'security'}
        <div class="field">
          <span class="label">Identidad de este equipo</span>
          <code class="identity">{app.me?.id}</code>
          <p class="hint">
            Tu identidad es una clave guardada solo en este equipo. Si borras los datos de la app,
            no se puede recuperar.
          </p>
        </div>
        <div class="field">
          <span class="label">Cifrado</span>
          {#if security}
            <ul class="facts">
              <li>
                <strong>Datos en este equipo</strong>
                {#if security.keyStore === 'keyring'}
                  Cifrados. La clave está en el llavero del sistema.
                {:else if security.keyStore === 'file'}
                  Cifrados. No hay llavero del sistema disponible, así que la clave está en un
                  archivo junto a los datos: protege menos si alguien copia la carpeta entera.
                {:else}
                  Sin cifrar.
                {/if}
              </li>
              <li>
                <strong>Mensajes</strong>
                Cifrados de extremo a extremo, con claves que rotan y protección frente a
                ordenadores cuánticos (X25519 + ML-KEM-768).
              </li>
              <li>
                <strong>Firmas</strong>
                Cada mensaje va firmado con Ed25519 y ML-DSA-65.
              </li>
            </ul>
            <p class="hint">Este diseño no ha sido auditado por terceros.</p>
          {:else}
            {@render pending(securityError, loadSecurity)}
          {/if}
        </div>
      {:else}
        <div class="field">
          <span class="label">Versión</span>
          <div class="version">
            <span>friendzz {updates.current ?? 'en desarrollo'}</span>
            {#if updates.enabled}
              {#if updates.available}
                <button
                  class="btn primary"
                  onclick={() => updates.install()}
                  disabled={updates.installing}
                >
                  {updates.installing ? 'Instalando…' : `Actualizar a ${updates.available.version}`}
                </button>
              {:else}
                <button
                  class="btn quiet"
                  onclick={() => updates.check(true)}
                  disabled={updates.checking}
                >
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
        <div class="field">
          <span class="label">Proyecto</span>
          <p class="hint">
            friendzz es software libre: el código, las versiones y el sitio donde avisar de fallos
            están en su página.
          </p>
          <button class="btn quiet project" onclick={() => openLink(PROJECT)}>
            Abrir la página del proyecto
          </button>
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
    /* Alto fijo: la ventana no salta al cambiar de sección. */
    height: min(580px, calc(100dvh - 200px));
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
    white-space: nowrap;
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
      overflow-x: auto;
    }
    .nav button {
      flex: none;
    }
  }

  form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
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
  .failed {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--danger-soft);
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  .failed span {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .failed .btn {
    flex: none;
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
  .switch-row:disabled {
    opacity: 0.6;
    cursor: default;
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
    line-height: 1.5;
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
  .notice {
    margin: 0;
    color: var(--warning);
    font-size: var(--t-xs);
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

  .version {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-3);
  }
  .version .btn {
    flex: none;
  }
  .project {
    align-self: flex-start;
  }
</style>
