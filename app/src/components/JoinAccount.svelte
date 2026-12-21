<script lang="ts">
  // «Ya tengo cuenta»: el dispositivo nuevo pega el código que le da otro
  // suyo y comprueba los 4 números. Aquí nunca se escriben las 12 palabras
  // (decisión 1 del apartado 9).
  import { t } from '../lib/i18n.svelte';
  import { account, MAX_DEVICES } from '../lib/account.svelte';
  import Icon from './Icon.svelte';

  let code = $state('');
  const join = $derived(account.join);

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!code.trim() || join?.step === 'connecting') return;
    void account.joinWithCode(code);
  }

  function back() {
    account.cancelJoin();
    account.joining = false;
  }


  const failure = $derived(
    join?.step !== 'failed'
      ? null
      : {
          invalid: [t('Eso no es un código de friendzz.'), t('Cópialo entero desde tu otro dispositivo, en Ajustes › Cuenta y dispositivos › Añadir dispositivo.')],
          expired: [t('El código ha caducado.'), t('Dura 10 minutos y sirve una vez. Crea otro en tu otro dispositivo.')],
          offline: [t('Tu otro dispositivo no responde.'), t('Tiene que estar abierto, con friendzz en marcha y con la ventana de «Añadir dispositivo» a la vista.')],
          full: [t('Tu cuenta ya tiene {max} dispositivos.', { max: MAX_DEVICES }), t('Quita uno que no uses desde otro dispositivo y vuelve a intentarlo.')],
          rejected: [t('Tu otro dispositivo ha dicho que no.'), t('Si fuiste tú por error, crea otro código y vuelve a probar.')],
        }[join.reason],
  );
</script>

<main>
  <div class="card">
    <span class="brand">friendzz</span>

    {#if join?.step === 'check'}
      <h1>{t('Confirma en tu otro dispositivo')}</h1>
      <p class="lead">
        {t('Comprueba que allí salen estos mismos números y pulsa «Sí, añadirlo».')}
      </p>
      <div class="check" aria-label={t('Números de comprobación: {n}', { n: join.check.split('').join(' ') })}>
        {#each join.check.split('') as digit, i (i)}<span>{digit}</span>{/each}
      </div>
      <p class="wait" role="status"><span class="spinner"></span> {t('Esperando la respuesta…')}</p>
      <button class="btn quiet" onclick={back}>{t('Cancelar')}</button>
    {:else}
      <h1>{t('Ya tengo cuenta')}</h1>
      <p class="lead">
        {t('Pega el código que te da tu otro dispositivo, en Ajustes › Cuenta y dispositivos › Añadir dispositivo.')}
      </p>
      <form onsubmit={submit}>
        <div class="field">
          <label for="join-code">{t('Código')}</label>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="join-code"
            class="input code"
            bind:value={code}
            placeholder="fzl_…"
            autocomplete="off"
            spellcheck="false"
            autofocus
            disabled={join?.step === 'connecting'}
            aria-invalid={!!failure}
            aria-describedby={failure ? 'join-error' : undefined}
            oninput={() => failure && account.cancelJoin()}
          />
        </div>
        {#if failure}
          <div class="failed" id="join-error" role="alert">
            <Icon name="alert" size={16} />
            <p><strong>{failure[0]}</strong> {failure[1]}</p>
          </div>
        {/if}
        <div class="actions">
          <button type="button" class="btn quiet" onclick={back}>{t('Volver')}</button>
          <button class="btn primary" disabled={!code.trim() || join?.step === 'connecting'}>
            {join?.step === 'connecting' ? t('Conectando…') : t('Continuar')}
          </button>
        </div>
      </form>
      <p class="note">
        <Icon name="lock" size={14} />
        {t('Aquí no se escriben tus 12 palabras. Si una página te las pide para entrar, es un engaño.')}
      </p>
    {/if}
  </div>
</main>

<style>
  main {
    height: 100%;
    display: grid;
    place-items: center;
    padding: var(--s-5);
    background: var(--canvas);
  }
  .card {
    width: min(480px, 100%);
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    padding: var(--s-6);
    border: 1px solid var(--line);
    border-radius: var(--r-xl);
    background: var(--panel);
    animation: rise-in var(--enter-slow);
  }
  .brand {
    color: var(--accent);
    font-weight: var(--w-strong);
    letter-spacing: 0.02em;
  }
  h1 {
    font-size: var(--t-xl);
  }
  p {
    margin: 0;
  }
  .lead {
    color: var(--n-6);
  }
  form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .code {
    font-family: var(--mono);
  }
  .failed {
    display: flex;
    gap: var(--s-2);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--danger-soft);
    color: var(--danger);
    font-size: var(--t-sm);
  }
  .failed :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .failed p {
    color: var(--n-8);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .actions .btn:first-child {
    margin-right: auto;
  }
  .note {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    padding-top: var(--s-3);
    border-top: 1px solid var(--line);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .note :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .check {
    display: flex;
    justify-content: center;
    gap: var(--s-2);
  }
  .check span {
    display: grid;
    place-items: center;
    width: 56px;
    height: 64px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--n-0);
    font-family: var(--mono);
    font-size: var(--t-2xl);
    font-weight: var(--w-strong);
  }
  .wait {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    color: var(--n-7);
    font-size: var(--t-sm);
  }
  .card > .btn {
    align-self: center;
  }
</style>
