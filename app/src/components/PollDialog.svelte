<script lang="ts">
  import { spell } from '../lib/spell.svelte';
  // Diálogo para crear una encuesta en el chat abierto.
  import { tick } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';

  let { onclose }: { onclose: () => void } = $props();

  const MIN = 2;
  const MAX = 10;

  let question = $state('');
  let options = $state(['', '']);
  let multiple = $state(false);
  let busy = $state(false);
  let error = $state('');
  let list = $state<HTMLElement>();

  const filled = $derived(options.map((o) => o.trim()).filter((o) => o));
  const repeated = $derived(new Set(filled).size !== filled.length);
  const ready = $derived(question.trim() !== '' && filled.length >= MIN && !repeated);

  async function add() {
    if (options.length >= MAX) return;
    options.push('');
    await tick();
    list?.querySelector<HTMLInputElement>('li:last-child input')?.focus();
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!ready || busy) return;
    busy = true;
    error = '';
    try {
      await app.sendPoll(question.trim(), filled, multiple);
      onclose();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<Modal title={t('Crear encuesta')} {onclose}>
  <form onsubmit={submit}>
    <div class="field">
      <label for="poll-question">{t('Pregunta')}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="poll-question"
        class="input"
        spellcheck={spell.on}
        bind:value={question}
        maxlength="300"
        placeholder={t('¿Qué quieres preguntar?')}
        autocomplete="off"
        autofocus
      />
    </div>

    <div class="field">
      <span class="label" id="poll-options">{t('Opciones')}</span>
      <ul bind:this={list} aria-labelledby="poll-options">
        {#each options as _, i (i)}
          <li>
            <input
              class="input"
              spellcheck={spell.on}
              bind:value={options[i]}
              maxlength="100"
              placeholder={t('Opción {n}', { n: i + 1 })}
              aria-label={t('Opción {n}', { n: i + 1 })}
              autocomplete="off"
            />
            {#if options.length > MIN}
              <button
                type="button"
                class="icon-btn"
                onclick={() => options.splice(i, 1)}
                title={t('Quitar opción')}
                aria-label={t('Quitar opción')}
              >
                <Icon name="x" size={16} />
              </button>
            {/if}
          </li>
        {/each}
      </ul>
      {#if options.length < MAX}
        <button type="button" class="btn quiet add" onclick={add}>
          <Icon name="plus" size={16} /> {t('Añadir opción')}
        </button>
      {/if}
      {#if repeated}<p class="error">{t('Las opciones no pueden repetirse.')}</p>{/if}
    </div>

    <button
      type="button"
      class="switch-row"
      role="switch"
      aria-checked={multiple}
      onclick={() => (multiple = !multiple)}
    >
      <span class="switch-text">
        <span class="switch-title">{t('Permitir elegir varias')}</span>
        <span class="switch-hint">{t('Cada persona puede marcar más de una opción.')}</span>
      </span>
      <span class="switch" class:on={multiple} aria-hidden="true"></span>
    </button>

    <p class="hint">{t('Los votos se ven: cualquiera del chat sabe quién eligió qué.')}</p>
    {#if error}<p class="error">{error}</p>{/if}

    <button class="btn primary send" type="submit" disabled={!ready || busy}>
      {t('Crear encuesta')}
    </button>
  </form>
</Modal>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    max-height: 40vh;
    overflow-y: auto;
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--s-1);
  }
  .add {
    align-self: flex-start;
  }
  .send {
    align-self: flex-end;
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
  .switch-row:hover {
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
</style>
