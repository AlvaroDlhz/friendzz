<script lang="ts">
  // Una encuesta dentro de un mensaje: la pregunta, las opciones con su
  // recuento y, para quien la hizo, cómo cerrarla.
  import { t, tn } from '../lib/i18n.svelte';
  import type { Message, Poll } from '../lib/api';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  let { msg, poll }: { msg: Message; poll: Poll } = $props();

  let busy = $state(false);
  /** Se ha pedido cerrarla y falta confirmarlo. */
  let closing = $state(false);

  const mine = $derived(poll.options.flatMap((o, i) => (o.mine ? [i] : [])));

  async function run(action: Promise<void>) {
    if (busy) return;
    busy = true;
    try {
      await action;
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }

  function vote(i: number) {
    const chosen = mine.includes(i);
    // Con una sola opción, tocar otra cambia el voto; tocar la mía lo quita.
    const next = poll.multiple
      ? chosen
        ? mine.filter((o) => o !== i)
        : [...mine, i]
      : chosen
        ? []
        : [i];
    void run(app.votePoll(msg.id, next));
  }

  function close() {
    closing = false;
    void run(app.closePoll(msg.id));
  }

  const percent = (votes: number) => (poll.voters > 0 ? Math.round((votes / poll.voters) * 100) : 0);
</script>

<div class="poll" class:closed={poll.closed}>
  <p class="question">{msg.text}</p>
  <p class="how">
    <Icon name="poll" size={14} />
    {poll.closed
      ? t('Encuesta cerrada')
      : poll.multiple
        ? t('Puedes elegir varias')
        : t('Elige una opción')}
  </p>
  <ul>
    {#each poll.options as option, i (i)}
      <li>
        <button
          class="option"
          class:on={option.mine}
          role={poll.multiple ? 'checkbox' : 'radio'}
          aria-checked={option.mine}
          disabled={poll.closed || busy}
          onclick={() => vote(i)}
          title={option.voters.join(', ') || undefined}
        >
          <span class="fill" style:width="{percent(option.votes)}%"></span>
          <span class="mark" class:round={!poll.multiple}>
            {#if option.mine}<Icon name="check" size={12} />{/if}
          </span>
          <span class="label">{option.text}</span>
          <span class="count">{option.votes}</span>
        </button>
      </li>
    {/each}
  </ul>
  <p class="foot">
    <span>
      {poll.voters === 0
        ? t('Nadie ha votado todavía')
        : tn(poll.voters, 'Ha votado {n} persona', 'Han votado {n} personas')}
    </span>
    {#if msg.mine && !poll.closed}
      {#if closing}
        <span class="ask">
          {t('¿Cerrarla? Ya no se podrá votar.')}
          <button class="link" onclick={close}>{t('Sí, cerrar')}</button>
          <button class="link" onclick={() => (closing = false)}>{t('No')}</button>
        </span>
      {:else}
        <button class="link" onclick={() => (closing = true)}>{t('Cerrar encuesta')}</button>
      {/if}
    {/if}
  </p>
</div>

<style>
  .poll {
    width: min(340px, 100%);
    min-width: min(260px, 100%);
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-1) 0;
  }
  p {
    margin: 0;
  }
  .question {
    font-weight: var(--w-strong);
    overflow-wrap: anywhere;
    user-select: text;
  }
  .how {
    display: flex;
    align-items: center;
    gap: var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .option {
    position: relative;
    width: 100%;
    min-height: var(--control);
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--quote);
    box-shadow: inset 0 0 0 1px var(--line);
    overflow: hidden;
    text-align: left;
    transition:
      background var(--fast),
      box-shadow var(--fast);
  }
  .option:hover:not(:disabled) {
    background: var(--quote-hover);
  }
  .option.on {
    box-shadow: inset 0 0 0 1px var(--line-focus);
  }
  .option:disabled {
    cursor: default;
  }
  /* La barra con la parte de votos de la opción. */
  .fill {
    position: absolute;
    inset: 0 auto 0 0;
    background: var(--line);
    transition: width var(--enter-slow);
  }
  .option.on .fill {
    background: var(--line-strong);
  }
  .mark,
  .label,
  .count {
    position: relative;
  }
  .mark {
    flex: none;
    width: 16px;
    height: 16px;
    display: grid;
    place-items: center;
    border-radius: var(--r-xs);
    box-shadow: inset 0 0 0 1.5px var(--n-5);
    color: var(--on-primary);
  }
  .mark.round {
    border-radius: 50%;
  }
  .on .mark {
    background: var(--primary);
    box-shadow: none;
  }
  .closed .option:not(.on) .mark {
    visibility: hidden;
  }
  .label {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .count {
    flex: none;
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
  }
  .foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-1) var(--s-3);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .ask {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2);
  }
  .link {
    color: var(--n-8);
    font-weight: var(--w-strong);
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .link:hover {
    text-decoration-thickness: 2px;
  }
</style>
