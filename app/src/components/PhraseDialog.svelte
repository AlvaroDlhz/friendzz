<script lang="ts">
  // Las 12 palabras: verlas y apuntarlas, comprobando 3 al azar. Si ya se
  // apuntaron no se pueden volver a ver: solo comprobar que se tienen bien.
  import { i18n, t, tn } from '../lib/i18n.svelte';
  import { account } from '../lib/account.svelte';
  import { message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import WordsInput from './WordsInput.svelte';

  let { onclose }: { onclose: () => void } = $props();

  const confirmed = account.phrase.state === 'confirmed';
  type Step = 'intro' | 'show' | 'check' | 'done' | 'verify';
  let step = $state<Step>(confirmed ? 'verify' : 'intro');

  let list = $state<string[] | null>(null);
  let busy = $state(false);
  let error = $state('');
  let typed = $state<string[]>(Array(12).fill(''));
  let wrong = $state<number[]>([]);
  /** Resultado de «Comprobar mis palabras». */
  let verified = $state<boolean | null>(null);

  /** Tres posiciones al azar, en orden. */
  function pickThree(): number[] {
    const all = Array.from({ length: 12 }, (_, i) => i);
    for (let i = all.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [all[i], all[j]] = [all[j], all[i]];
    }
    return all.slice(0, 3).sort((a, b) => a - b);
  }
  let asked = $state(pickThree());

  const filled = $derived(
    (step === 'verify' ? typed : asked.map((p) => typed[p])).every((w) => w.trim()),
  );
  const unsaved = $derived(
    (step === 'check' || step === 'verify') && typed.some((w) => w.trim()) && verified !== true,
  );

  async function reveal() {
    busy = true;
    error = '';
    try {
      list = await account.showPhrase();
      step = 'show';
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function check(e: SubmitEvent) {
    e.preventDefault();
    if (!filled || busy) return;
    busy = true;
    error = '';
    try {
      if (step === 'verify') {
        wrong = await account.checkPhrase(typed);
        verified = wrong.length === 0;
      } else {
        wrong = await account.checkWords(Object.fromEntries(asked.map((p) => [p, typed[p]])));
        if (wrong.length === 0) {
          await account.confirmPhrase();
          step = 'done';
        }
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /** «1, 4 y 10», en el idioma elegido. */
  const positionsText = (ps: number[]) =>
    new Intl.ListFormat(i18n.locale, { type: 'conjunction' }).format(ps.map((p) => String(p + 1)));
</script>

<Modal
  title={step === 'verify' ? t('Comprobar mis palabras') : t('Tus 12 palabras')}
  {onclose}
  {unsaved}
>
  {#snippet children(close)}
    {#if step === 'intro'}
      <div class="lead">
        <span class="badge"><Icon name="key" size={20} /></span>
        <p>
          {t(
            'Son la llave de tu cuenta. Las necesitarás para añadir o quitar un dispositivo, y para borrar o pasar a otra persona un servidor tuyo.',
          )}
        </p>
      </div>
      <ul class="rules">
        <li>{t('Apúntalas en papel, en orden. No hagas captura ni las guardes en el ordenador.')}</li>
        <li>{t('friendzz nunca te las pedirá para otra cosa. Si alguien te las pide, es un engaño.')}</li>
        <li>{t('Cuando las compruebes, ya no se podrán volver a ver.')}</li>
      </ul>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button class="btn quiet" onclick={close}>{t('Ahora no')}</button>
        <!-- svelte-ignore a11y_autofocus -->
        <button class="btn primary" onclick={reveal} disabled={busy} autofocus>
          {busy ? t('Cargando…') : t('Ver las palabras')}
        </button>
      </div>
    {:else if step === 'show' && list}
      <p class="hint">{t('Apúntalas en este orden.')}</p>
      <ol class="words" aria-label={t('Tus 12 palabras')}>
        {#each list as word, i (i)}
          <li><span class="n">{i + 1}</span><span class="word">{word}</span></li>
        {/each}
      </ol>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button
          class="btn primary"
          autofocus
          onclick={() => {
            typed = Array(12).fill('');
            wrong = [];
            step = 'check';
          }}
        >
          {t('Ya las he apuntado')}
        </button>
      </div>
    {:else if step === 'check'}
      <form class="form" onsubmit={check}>
        <p>
          {t('Para comprobar que las tienes, escribe las palabras {list}.', {
            list: positionsText(asked),
          })}
        </p>
        <WordsInput bind:words={typed} positions={asked} {wrong} disabled={busy} autofocus />
        {#if wrong.length}
          <p class="error" role="alert">
            {tn(
              wrong.length,
              'La palabra {list} no coincide. Revisa lo que apuntaste.',
              'Las palabras {list} no coinciden. Revisa lo que apuntaste.',
              { list: positionsText(wrong) },
            )}
          </p>
        {/if}
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <div class="actions">
          <button type="button" class="btn quiet" onclick={() => (step = 'show')}>
            {t('Volver a verlas')}
          </button>
          <button class="btn primary" disabled={!filled || busy}>
            {busy ? t('Comprobando…') : t('Comprobar')}
          </button>
        </div>
      </form>
    {:else if step === 'done'}
      <div class="lead">
        <span class="badge ok"><Icon name="check" size={20} /></span>
        <p>
          <strong>{t('Tus palabras están apuntadas.')}</strong>
          {t('Guarda el papel en un sitio seguro. Desde ahora no se pueden volver a ver aquí, pero puedes comprobarlas en Ajustes.')}
        </p>
      </div>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="btn primary" onclick={close} autofocus>{t('Hecho')}</button>
      </div>
    {:else if step === 'verify'}
      <form class="form" onsubmit={check}>
        <p>{t('Escríbelas para saber si las tienes bien apuntadas. No salen de este dispositivo.')}</p>
        <WordsInput bind:words={typed} {wrong} disabled={busy} autofocus />
        {#if verified === true}
          <p class="ok-text" role="status"><Icon name="check" size={16} /> {t('Están bien apuntadas.')}</p>
        {:else if verified === false}
          <p class="error" role="alert">
            {tn(wrong.length, 'No coincide la palabra {list}.', 'No coinciden las palabras {list}.', {
              list: positionsText(wrong),
            })}
          </p>
        {/if}
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <div class="actions">
          {#if verified === true}
            <button type="button" class="btn primary" onclick={close}>{t('Hecho')}</button>
          {:else}
            <button type="button" class="btn quiet" onclick={close}>{t('Cancelar')}</button>
            <button class="btn primary" disabled={!filled || busy}>
              {busy ? t('Comprobando…') : t('Comprobar')}
            </button>
          {/if}
        </div>
      </form>
    {/if}
  {/snippet}
</Modal>

<style>
  p {
    margin: 0;
  }
  .lead {
    display: flex;
    gap: var(--s-3);
    align-items: flex-start;
  }
  .badge {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: var(--r-md);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .badge.ok {
    background: color-mix(in srgb, var(--success) 14%, transparent);
    color: var(--success);
  }
  .rules {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    margin: 0;
    padding-left: var(--s-5);
    color: var(--n-7);
    font-size: var(--t-sm);
  }
  .words {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--s-2);
    margin: 0;
    padding: 0;
    list-style: none;
    /* Que no se copien sin querer. */
    user-select: none;
  }
  .words li {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control);
    padding: 0 var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--n-0);
  }
  .words .n {
    width: 2ch;
    color: var(--n-5);
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
  .words .word {
    font-weight: var(--w-medium);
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
  .ok-text {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--success);
    font-size: var(--t-sm);
  }
</style>
