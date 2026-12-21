<script lang="ts">
  // Ajustes › Cuenta y dispositivos: las 12 palabras y los dispositivos de
  // la cuenta. Los nombres de los dispositivos solo los ve la persona.
  import { tick } from 'svelte';
  import { dateFormat, t } from '../lib/i18n.svelte';
  import { account, ago, MAX_DEVICES, type Device } from '../lib/account.svelte';
  import { message as errorText, app } from '../lib/state.svelte';
  import ComposerMenu, { type ComposerOption } from './ComposerMenu.svelte';
  import Icon from './Icon.svelte';

  const day = dateFormat({ day: 'numeric', month: 'short', year: 'numeric' });

  const active = $derived(
    [...account.active].sort((a, b) => Number(b.thisOne) - Number(a.thisOne) || b.lastSeen - a.lastSeen),
  );
  const removed = $derived(account.devices.filter((d) => d.revoked));
  const full = $derived(active.length >= MAX_DEVICES);

  // ---- Renombrar en la misma fila ----
  let renaming = $state<string | null>(null);
  let newName = $state('');
  let saving = $state(false);
  let nameInput = $state<HTMLInputElement>();
  let rows = $state<Record<string, HTMLElement>>({});

  async function startRename(device: Device) {
    renaming = device.id;
    newName = device.name;
    await tick();
    nameInput?.select();
  }
  async function saveRename(device: Device) {
    const name = newName.trim();
    if (!name || name === device.name) return endRename(device);
    saving = true;
    try {
      await account.renameDevice(device.id, name);
      endRename(device);
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      saving = false;
    }
  }
  function endRename(device: Device) {
    renaming = null;
    void tick().then(() => rows[device.id]?.querySelector<HTMLElement>('.more')?.focus());
  }

  // ---- Menú: botón «…», clic derecho, tecla de menú ----
  let menu = $state<{ device: Device; anchor: HTMLElement; at?: { x: number; y: number } } | null>(null);
  function openMenu(e: MouseEvent, device: Device, anchor: HTMLElement) {
    e.preventDefault();
    menu = { device, anchor, at: e.button === 2 ? { x: e.clientX, y: e.clientY } : undefined };
  }
  const options = (device: Device): ComposerOption[] => [
    { id: 'rename', icon: 'pencil', label: t('Cambiar el nombre'), hint: t('Solo lo ves tú') },
    {
      id: 'remove',
      icon: 'trash',
      label: device.thisOne ? t('Quitar este dispositivo') : t('Quitar de la cuenta'),
      hint: t('Pide tus 12 palabras'),
    },
  ];
  function pick(option: ComposerOption, device: Device) {
    menu = null;
    if (option.id === 'rename') void startRename(device);
    else remove(device);
  }
  function remove(device: Device) {
    account.dialog = { kind: 'remove', device: device.id };
  }

  function seen(device: Device): string {
    if (device.thisOne || device.online) return t('Activo ahora');
    return t('Usado por última vez {when}', { when: ago(device.lastSeen) });
  }
</script>

<section class="field">
  <span class="label">{t('Tus 12 palabras')}</span>
  <div class="phrase" class:todo={account.phrase.state === 'pending'}>
    <span class="badge"><Icon name="key" size={18} /></span>
    <div class="text">
      {#if account.phrase.state === 'confirmed'}
        <strong>{t('Apuntadas')}</strong>
        <span class="hint">
          {t('Las comprobaste el {date}. Ya no se pueden volver a ver.', {
            date: day.format(account.phrase.confirmedAt ?? Date.now()),
          })}
        </span>
      {:else}
        <strong>{t('Aún no las has apuntado')}</strong>
        <span class="hint">{t('Sin ellas no podrás añadir otro dispositivo ni borrar tus servidores.')}</span>
      {/if}
    </div>
    {#if account.phrase.state === 'confirmed'}
      <button class="btn quiet" onclick={() => (account.dialog = { kind: 'phrase' })}>
        {t('Comprobar mis palabras')}
      </button>
    {:else}
      <button class="btn primary" onclick={() => (account.dialog = { kind: 'phrase' })}>
        {t('Apuntarlas')}
      </button>
    {/if}
  </div>
</section>

<section class="field">
  <div class="head">
    <span class="label">{t('Dispositivos')}</span>
    <span class="count" title={t('Como máximo, {max} a la vez', { max: MAX_DEVICES })}>
      {t('{n} de {max}', { n: active.length, max: MAX_DEVICES })}
    </span>
    <button
      class="btn quiet small add"
      disabled={full}
      onclick={() =>
        (account.dialog = { kind: account.phrase.state === 'confirmed' ? 'add' : 'phrase' })}
    >
      <Icon name="plus" size={14} />
      {t('Añadir dispositivo')}
    </button>
  </div>
  <p class="hint">
    {#if full}
      {t('Ya tienes {max}. Quita uno para añadir otro.', { max: MAX_DEVICES })}
    {:else if account.phrase.state !== 'confirmed'}
      {t('Para añadir un dispositivo, primero apunta tus 12 palabras.')}
    {:else}
      {t('Los nombres solo los ves tú. Los demás te ven como una sola persona.')}
    {/if}
  </p>

  <ul class="devices">
    {#each active as device (device.id)}
      <li
        bind:this={rows[device.id]}
        class:menued={menu?.device.id === device.id}
        oncontextmenu={(e) => openMenu(e, device, e.currentTarget)}
      >
        <span class="icon" class:online={device.online || device.thisOne}>
          <Icon name={device.kind === 'laptop' ? 'laptop' : 'monitor'} size={18} />
        </span>
        <div class="text">
          {#if renaming === device.id}
            <!-- svelte-ignore a11y_autofocus -->
            <input
              class="input rename"
              bind:this={nameInput}
              bind:value={newName}
              maxlength="40"
              disabled={saving}
              aria-label={t('Nombre del dispositivo')}
              onkeydown={(e) => {
                if (e.key === 'Enter') void saveRename(device);
                if (e.key === 'Escape') {
                  e.preventDefault();
                  e.stopPropagation();
                  endRename(device);
                }
              }}
              onblur={() => void saveRename(device)}
            />
          {:else}
            <span class="name">
              <span class="ellipsis" title={device.name}>{device.name}</span>
              {#if device.thisOne}<span class="tag">{t('Este dispositivo')}</span>{/if}
            </span>
          {/if}
          <span class="sub">
            <span class:live={device.online || device.thisOne}>{seen(device)}</span>
            <span aria-hidden="true">·</span>
            {#if device.name !== device.browser}<span>{device.browser}</span><span aria-hidden="true">·</span>{/if}
            <span>{t('Añadido el {date}', { date: day.format(device.added) })}</span>
          </span>
        </div>
        <button
          class="icon-btn more"
          aria-label={t('Opciones de {name}', { name: device.name })}
          aria-haspopup="menu"
          onclick={(e) => openMenu(e, device, e.currentTarget)}
        >
          <Icon name="more" size={16} />
        </button>
      </li>
    {/each}
  </ul>

  {#if removed.length}
    <details class="removed">
      <summary>{t('Quitados ({n})', { n: removed.length })}</summary>
      <ul class="devices">
        {#each removed as device (device.id)}
          <li class="gone">
            <span class="icon"><Icon name={device.kind === 'laptop' ? 'laptop' : 'monitor'} size={18} /></span>
            <div class="text">
              <span class="name"><span class="ellipsis">{device.name}</span></span>
              <span class="sub">
                {t('Quitado el {date}', { date: day.format(device.revokedAt ?? 0) })}
              </span>
            </div>
          </li>
        {/each}
      </ul>
    </details>
  {/if}
</section>

{#if menu}
  {@const { device, anchor, at } = menu}
  {#key at}
    <ComposerMenu
      title={device.name}
      options={options(device)}
      {anchor}
      {at}
      end={!at}
      onpick={(option) => pick(option, device)}
      onclose={() => (menu = null)}
    />
  {/key}
{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
  }
  .phrase {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-0);
  }
  .phrase.todo {
    border-color: color-mix(in srgb, var(--accent) 40%, transparent);
  }
  .badge {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    line-height: 1.35;
  }
  .text .hint {
    font-size: var(--t-xs);
  }
  .phrase .btn {
    flex: none;
  }
  .head {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }
  .head .label {
    margin: 0;
  }
  .count {
    color: var(--n-6);
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
  }
  .add {
    margin-left: auto;
  }
  .devices {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    margin: var(--s-2) 0 0;
    padding: 0;
    list-style: none;
  }
  .devices li {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    min-height: 56px;
    padding: var(--s-2) var(--s-2) var(--s-2) var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--n-0);
    transition: background var(--fast);
  }
  .devices li:hover,
  .devices li.menued {
    background: var(--n-2);
  }
  .icon {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--n-7);
  }
  .icon.online::after {
    content: '';
    position: absolute;
    right: -2px;
    bottom: -2px;
    width: 10px;
    height: 10px;
    border: 2px solid var(--n-0);
    border-radius: var(--r-full);
    background: var(--success);
  }
  .name {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
    font-weight: var(--w-strong);
  }
  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag {
    flex: none;
    padding: 1px var(--s-2);
    border-radius: var(--r-full);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
  }
  .sub {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .sub .live {
    color: var(--success);
  }
  .rename {
    height: 28px;
  }
  .more {
    flex: none;
  }
  .removed {
    margin-top: var(--s-3);
  }
  .removed summary {
    width: max-content;
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    cursor: pointer;
  }
  .removed summary:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .gone {
    opacity: 0.6;
  }
</style>
