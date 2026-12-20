<script lang="ts">
  // Mi perfil: la tarjeta que ven los demás, que cambia mientras se escribe,
  // y debajo lo que la forma.
  import type { Snippet } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  import { call, type OwnStatus } from '../lib/api';
  import { playingLabel, statusLabel } from '../lib/format';
  import { draft } from '../lib/profile.svelte';
  import { spell } from '../lib/spell.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import CodeBox from './CodeBox.svelte';
  import Icon from './Icon.svelte';
  import PhotoPicker from './PhotoPicker.svelte';

  let {
    code,
    codeError,
    retryCode,
    pending,
  }: {
    code: string | null;
    codeError: string;
    retryCode: () => void;
    /** Cómo se enseñan en Ajustes los fallos que se pueden reintentar. */
    pending: Snippet<[string, () => void]>;
  } = $props();

  const STATUSES: OwnStatus[] = ['online', 'away', 'dnd', 'invisible'];

  let busy = $state(false);
  let error = $state('');

  const status = $derived(app.me?.status ?? 'online');
  /** En «invisible», a los demás les sale desconectado. */
  const seen = $derived(status === 'invisible' ? 'offline' : status);
  const name = $derived(draft.name.trim());
  const phrase = $derived(draft.phrase.trim());
  const handleOk = $derived(/^[a-z0-9_.]{3,20}$/.test(draft.cleanHandle));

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

  /** El estado se aplica al elegirlo; la frase guardada se conserva. */
  const pickStatus = (next: OwnStatus) =>
    run(async () => {
      if (app.me && app.me.status !== next) await app.setStatus(next, app.me.statusText);
    });

  /** Con las flechas se pasa de un estado a otro, como en cualquier grupo. */
  async function onStatusKey(e: KeyboardEvent) {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const group = e.currentTarget as HTMLElement;
    const at = (STATUSES.indexOf(status) + step + STATUSES.length) % STATUSES.length;
    await pickStatus(STATUSES[at]);
    group.querySelectorAll<HTMLElement>('[role=radio]')[at]?.focus();
  }

  function save(e: SubmitEvent) {
    e.preventDefault();
    if (!name || !handleOk || !draft.changed) return;
    void run(async () => {
      if (!app.me) return;
      // El @ primero: si no vale, no se cambia nada más.
      if (draft.cleanHandle !== app.me.handle) await call('setHandle', { text: draft.cleanHandle });
      if (name !== app.me.name) await call('setName', { name });
      if (phrase !== app.me.statusText) await app.setStatus(app.me.status, phrase);
      await app.refresh();
      draft.clear();
      app.notify(t('Perfil actualizado'));
    });
  }

  function discard() {
    error = '';
    draft.clear();
  }
</script>

<section class="seen">
  <h3 class="label">{t('Así te ven los demás')}</h3>
  <PhotoPicker
    id={app.me?.id ?? ''}
    name={name || (app.me?.name ?? '')}
    image={app.me?.avatar ?? null}
    save={(data) => app.setAvatar(data)}
  >
    {#snippet card({ pick, remove, busy: saving, over })}
      <div class="card" class:over>
        <button
          class="photo"
          type="button"
          onclick={pick}
          disabled={saving}
          title={t('PNG, JPG o WebP. Podrás recortarla antes de guardarla.')}
          aria-label={app.me?.avatar ? t('Cambiar imagen') : t('Subir imagen')}
        >
          <Avatar
            id={app.me?.id ?? ''}
            name={name || (app.me?.name ?? '')}
            size={104}
            image={app.me?.avatar ?? null}
          />
          <span class="lens">
            {#if saving}<span class="spinner"></span>{:else}<Icon name="pencil" size={14} />{/if}
          </span>
        </button>
        <div class="who">
          <p class="name" class:blank={!name}>{name || t('Tu nombre')}</p>
          <p class="sub">
            <span class="at-name">@{draft.cleanHandle}</span>
            <span class="now"><span class="status-dot {seen}"></span>{statusLabel(seen)}</span>
          </p>
          {#if phrase}<p class="phrase">{phrase}</p>{/if}
          {#if app.me?.activity}<p class="sub">{playingLabel(app.me.activity)}</p>{/if}
        </div>
        {#if app.me?.avatar}
          <button
            class="icon-btn remove"
            type="button"
            onclick={remove}
            disabled={saving}
            title={t('Quitar foto')}
            aria-label={t('Quitar foto')}
          >
            <Icon name="trash" size={16} />
          </button>
        {/if}
        {#if over}<span class="drop">{t('Suelta la foto aquí')}</span>{/if}
      </div>
    {/snippet}
  </PhotoPicker>

  <div
    class="statuses"
    role="radiogroup"
    tabindex="-1"
    aria-label={t('Estado')}
    onkeydown={onStatusKey}
  >
    {#each STATUSES as option (option)}
      <button
        type="button"
        role="radio"
        aria-checked={status === option}
        aria-disabled={busy}
        tabindex={status === option ? 0 : -1}
        onclick={() => pickStatus(option)}
      >
        <span class="status-dot {option}"></span>
        {statusLabel(option)}
      </button>
    {/each}
  </div>
  {#if status === 'invisible'}
    <p class="hint">{t('Los demás te ven desconectado, pero sigues recibiendo mensajes.')}</p>
  {/if}
</section>

<form id="profile-form" onsubmit={save}>
  <div class="pair">
    <div class="field">
      <label for="my-name">{t('Nombre')}</label>
      <input
        id="my-name"
        class="input"
        bind:value={draft.name}
        maxlength="64"
        autocomplete="off"
        aria-invalid={!name}
      />
    </div>
    <div class="field">
      <label for="my-handle">{t('Tu @')}</label>
      <div class="at" class:bad={!handleOk}>
        <span aria-hidden="true">@</span>
        <input
          id="my-handle"
          bind:value={draft.handle}
          maxlength="21"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          aria-invalid={!handleOk}
          aria-describedby="my-handle-hint"
        />
      </div>
    </div>
  </div>
  <p class="hint" class:bad={!handleOk} id="my-handle-hint">
    {t(
      'Con él te mencionan y te encuentran en los servidores que compartís. De 3 a 20 letras minúsculas, números, puntos o guiones bajos.',
    )}
  </p>
  <div class="field">
    <label for="my-phrase">{t('Frase de estado')}</label>
    <input
      id="my-phrase"
      class="input"
      spellcheck={spell.on}
      bind:value={draft.phrase}
      maxlength="80"
      placeholder={t('En clase, jugando, de viaje…')}
      autocomplete="off"
    />
  </div>
</form>

<section class="contact">
  {#if codeError}
    {@render pending(codeError, retryCode)}
  {:else}
    <CodeBox label={t('Tu código de contacto')} {code} primary={!draft.changed} />
    <p class="hint">{t('Compártelo con quien quieras que te añada.')}</p>
  {/if}
</section>

{#if draft.changed || error}
  <div class="bar">
    {#if error}
      <p class="error" role="alert">{error}</p>
    {:else}
      <p role="status">{t('Cambios sin guardar')}</p>
    {/if}
    {#if draft.changed}
      <button class="btn quiet" type="button" onclick={discard} disabled={busy}>
        {t('Descartar')}
      </button>
      <button
        class="btn primary"
        type="submit"
        form="profile-form"
        disabled={!name || !handleOk || busy}
      >
        {t('Guardar cambios')}
      </button>
    {/if}
  </div>
{/if}

<style>
  .seen,
  form,
  .contact {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  form {
    gap: var(--s-3);
  }
  p,
  h3 {
    margin: 0;
  }

  /* La tarjeta */
  .card {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--s-5);
    min-height: 144px;
    padding: var(--s-4) var(--s-5) var(--s-4) var(--s-4);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    background: var(--canvas);
    transition: border-color var(--fast);
  }
  .card.over {
    border-color: var(--line-focus);
  }
  .photo {
    position: relative;
    flex: none;
    display: grid;
    border-radius: 28%;
  }
  .photo :global(.face) {
    transition: filter var(--fast);
  }
  .photo:hover:not(:disabled) :global(.face) {
    filter: brightness(0.8);
  }
  .lens {
    position: absolute;
    right: -6px;
    bottom: -6px;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border: 3px solid var(--canvas);
    border-radius: var(--r-full);
    background: var(--n-4);
    color: var(--n-8);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .photo:hover:not(:disabled) .lens {
    background: var(--primary);
    color: var(--on-primary);
  }
  .who {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .name {
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    color: var(--n-8);
    font-size: var(--t-xl);
    font-weight: var(--w-strong);
    line-height: 1.2;
    overflow-wrap: anywhere;
  }
  .name.blank {
    color: var(--n-6);
  }
  .sub {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 var(--s-3);
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .at-name {
    overflow-wrap: anywhere;
  }
  .now {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .phrase {
    margin-top: var(--s-1);
    color: var(--n-7);
    font-size: var(--t-sm);
    line-height: 1.45;
    overflow-wrap: anywhere;
  }
  .remove {
    position: absolute;
    top: var(--s-2);
    right: var(--s-2);
    opacity: 0;
    transition:
      opacity var(--fast),
      background var(--fast),
      color var(--fast);
  }
  .card:hover .remove,
  .card:focus-within .remove {
    opacity: 1;
  }
  .remove:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .drop {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    border-radius: inherit;
    background: var(--veil-strong);
    color: var(--n-8);
    font-weight: var(--w-medium);
    pointer-events: none;
    animation: fade-in var(--enter);
  }

  /* El estado, en una sola fila */
  .statuses {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    padding: 3px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--n-0);
  }
  .statuses button {
    flex: 1 1 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 28px;
    padding: 0 var(--s-2);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    white-space: nowrap;
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .statuses button:hover {
    color: var(--n-8);
  }
  .statuses button[aria-checked='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }

  /* Los datos */
  .pair {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--s-3);
  }
  .field {
    min-width: 0;
  }
  .at {
    display: flex;
    align-items: center;
    height: var(--control);
    padding: 0 var(--s-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--n-0);
    color: var(--n-6);
    transition: border-color var(--fast);
  }
  .at:focus-within {
    border-color: var(--line-focus);
  }
  .at.bad,
  .input[aria-invalid='true'] {
    border-color: var(--danger);
  }
  .at input {
    flex: 1;
    min-width: 0;
    background: none;
    border: none;
    outline: none;
    color: var(--n-8);
  }
  .hint.bad {
    color: var(--danger);
  }
  .contact {
    padding-top: var(--s-4);
    border-top: 1px solid var(--line);
  }

  /* Solo aparece con algo por guardar, y siempre a la vista */
  .bar {
    position: sticky;
    bottom: 0;
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    margin-top: auto;
    padding: var(--s-2) var(--s-2) var(--s-2) var(--s-4);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--n-3);
    animation: rise-in var(--enter);
  }
  .bar p {
    flex: 1;
    min-width: 0;
    color: var(--n-8);
    font-size: var(--t-sm);
    overflow-wrap: anywhere;
  }
  .bar:has(.error) {
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  .bar .error {
    flex: 1 1 100%;
    padding-top: var(--s-1);
    color: var(--danger);
  }
  .bar .error::first-letter {
    text-transform: uppercase;
  }
</style>
