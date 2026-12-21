<script lang="ts">
  // Añadir un dispositivo, desde uno que ya está dentro: se escriben aquí las
  // 12 palabras (decisión 1), sale un código de un solo uso y, cuando el otro
  // se conecta, los dos enseñan los mismos 4 números para confirmar.
  import { onDestroy } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  import { account, MAX_DEVICES } from '../lib/account.svelte';
  import { copy } from '../lib/format';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import WordsInput from './WordsInput.svelte';

  let { onclose }: { onclose: () => void } = $props();

  let words = $state<string[]>(Array(12).fill(''));
  let wrong = $state<number[]>([]);
  let busy = $state(false);
  let error = $state('');
  let copied = $state(false);

  const link = $derived(account.link);
  const filled = $derived(words.every((w) => w.trim()));

  // Cuenta atrás del código.
  let now = $state(Date.now());
  const clock = setInterval(() => (now = Date.now()), 1000);
  onDestroy(() => {
    clearInterval(clock);
    // Cerrar la ventana anula el código si nadie lo ha usado.
    if (account.link?.step !== 'done') account.cancelLink();
    else account.link = null;
  });
  const left = $derived(link?.step === 'code' ? Math.max(0, link.expires - now) : 0);
  $effect(() => {
    if (link?.step === 'code' && left === 0) account.expireLink();
  });
  const mmss = $derived(
    `${Math.floor(left / 60_000)}:${String(Math.floor((left % 60_000) / 1000)).padStart(2, '0')}`,
  );

  async function start(e?: SubmitEvent) {
    e?.preventDefault();
    if (!filled || busy) return;
    busy = true;
    error = '';
    try {
      wrong = await account.startLink(words);
      // Las palabras no se guardan en la pantalla más de lo necesario.
      if (!wrong.length) words = Array(12).fill('');
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function answer(ok: boolean) {
    busy = true;
    try {
      await account.confirmLink(ok);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function copyCode(code: string) {
    if (await copy(code)) {
      copied = true;
      setTimeout(() => (copied = false), 1800);
    } else app.notify(t('No se pudo copiar. Selecciona el código y cópialo a mano.'), 'error');
  }

  function again() {
    account.cancelLink();
    words = Array(12).fill('');
    wrong = [];
  }
</script>

<Modal
  title={t('Añadir dispositivo')}
  {onclose}
  unsaved={!link && words.some((w) => w.trim())}
>
  {#snippet children(close)}
    {#if !link}
      <form class="form" onsubmit={start}>
        <p>
          {t('Escribe tus 12 palabras. Solo se escriben aquí, nunca en el dispositivo nuevo.')}
        </p>
        <WordsInput bind:words {wrong} disabled={busy} autofocus />
        {#if wrong.length}
          <p class="error" role="alert">
            {t('Las palabras no coinciden con las de tu cuenta. Revisa lo que apuntaste.')}
          </p>
        {/if}
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <div class="actions">
          <button type="button" class="btn quiet" onclick={close}>{t('Cancelar')}</button>
          <button class="btn primary" disabled={!filled || busy}>
            {busy ? t('Comprobando…') : t('Continuar')}
          </button>
        </div>
      </form>
    {:else if link.step === 'code'}
      <ol class="steps">
        <li>{t('En el otro navegador, abre friendzz y pulsa «Ya tengo cuenta».')}</li>
        <li>{t('Pega este código:')}</li>
      </ol>
      <div class="code">
        <code>{link.code}</code>
        <button class="btn quiet" onclick={() => copyCode(link.code)}>
          <Icon name={copied ? 'check' : 'copy'} size={16} />
          {copied ? t('Copiado') : t('Copiar')}
        </button>
      </div>
      <p class="wait" role="status">
        <span class="spinner"></span>
        {t('Esperando al otro dispositivo… El código caduca en {time}.', { time: mmss })}
      </p>
      <p class="hint">{t('Sirve una sola vez. Si alguien te lo pide, no se lo des.')}</p>
      <div class="actions">
        <button class="btn quiet" onclick={close}>{t('Cancelar')}</button>
      </div>
    {:else if link.step === 'peer'}
      <div class="peer">
        <span class="icon"><Icon name={link.kind === 'laptop' ? 'laptop' : 'monitor'} size={22} /></span>
        <div>
          <strong>{t('¿Es este tu dispositivo?')}</strong>
          <span class="hint">{link.browser}</span>
        </div>
      </div>
      <p>{t('Comprueba que el otro dispositivo enseña estos mismos números:')}</p>
      <div class="check" aria-label={t('Números de comprobación: {n}', { n: link.check.split('').join(' ') })}>
        {#each link.check.split('') as digit, i (i)}<span>{digit}</span>{/each}
      </div>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button class="btn quiet" onclick={() => answer(false)} disabled={busy}>
          {t('No lo reconozco')}
        </button>
        <!-- svelte-ignore a11y_autofocus -->
        <button class="btn primary" onclick={() => answer(true)} disabled={busy} autofocus>
          {t('Sí, añadirlo')}
        </button>
      </div>
    {:else if link.step === 'done'}
      <div class="lead">
        <span class="badge ok"><Icon name="check" size={20} /></span>
        <p>
          <strong>{t('{name} ya es parte de tu cuenta.', { name: link.device })}</strong>
          {t('Está copiando tus conversaciones. Deja los dos abiertos un rato; si se corta, seguirá al volver a abrirlos.')}
        </p>
      </div>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="btn primary" onclick={close} autofocus>{t('Hecho')}</button>
      </div>
    {:else if link.step === 'failed'}
      <div class="lead">
        <span class="badge bad"><Icon name="alert" size={20} /></span>
        <p>
          {#if link.reason === 'expired'}
            <strong>{t('El código ha caducado.')}</strong>
            {t('Nadie lo usó a tiempo. Crea otro cuando tengas el otro dispositivo a mano.')}
          {:else if link.reason === 'rejected'}
            <strong>{t('No se ha añadido nada.')}</strong>
            {t('El código ya no vale. Si no reconocías ese dispositivo, alguien vio tu código: no se lo des a nadie.')}
          {:else}
            <strong>{t('Ya tienes {max} dispositivos.', { max: MAX_DEVICES })}</strong>
            {t('Quita uno que no uses para poder añadir otro.')}
          {/if}
        </p>
      </div>
      <div class="actions">
        <button class="btn quiet" onclick={close}>{t('Cerrar')}</button>
        {#if link.reason !== 'full'}
          <!-- svelte-ignore a11y_autofocus -->
          <button class="btn primary" onclick={again} autofocus>{t('Crear otro código')}</button>
        {/if}
      </div>
    {/if}
  {/snippet}
</Modal>

<style>
  p {
    margin: 0;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .steps {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    margin: 0;
    padding-left: var(--s-5);
  }
  .code {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-2) var(--s-2) var(--s-2) var(--s-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--n-0);
  }
  .code code {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
    font-family: var(--mono);
    font-size: var(--t-md);
    letter-spacing: 0.02em;
  }
  .code .btn {
    flex: none;
  }
  .wait {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--n-7);
    font-size: var(--t-sm);
    font-variant-numeric: tabular-nums;
  }
  .peer,
  .lead {
    display: flex;
    gap: var(--s-3);
    align-items: center;
  }
  .lead {
    align-items: flex-start;
  }
  .peer div {
    display: flex;
    flex-direction: column;
  }
  .icon,
  .badge {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: var(--r-md);
    background: var(--n-3);
    color: var(--n-7);
  }
  .badge.ok {
    background: color-mix(in srgb, var(--success) 14%, transparent);
    color: var(--success);
  }
  .badge.bad {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .check {
    display: flex;
    justify-content: center;
    gap: var(--s-2);
  }
  .check span {
    display: grid;
    place-items: center;
    width: 48px;
    height: 56px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--n-0);
    font-family: var(--mono);
    font-size: var(--t-xl);
    font-weight: var(--w-strong);
  }
</style>
