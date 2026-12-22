<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // La barra de escribir mientras se graba un audio: tiempo, nivel de la voz,
  // cancelar y enviar. Si desaparece a mitad, la grabación se para.
  import { onMount, untrack } from 'svelte';
  import { formatClock } from '../lib/format';
  import { voiceNote } from '../lib/voiceNote.svelte';
  import Icon from './Icon.svelte';

  let {
    away,
    editing,
    onsend,
    oncancel,
    onstopedit,
  }: {
    /** La conversación no está a la vista: no se graba sin que se vea. */
    away: boolean;
    /** Encima de la barra hay un mensaje a medio editar. */
    editing: boolean;
    onsend: () => void;
    oncancel: () => void;
    onstopedit: () => void;
  } = $props();

  let root = $state<HTMLDivElement>();
  const own = voiceNote.key;

  onMount(() => {
    // El foco va al grupo y no a «Enviar»: la misma pulsación que abre esto
    // no puede enviar nada.
    root?.focus();
    return () => {
      if (voiceNote.key === own) voiceNote.interrupt();
    };
  });

  $effect(() => {
    if (away) untrack(() => voiceNote.interrupt());
  });

  const sending = $derived(voiceNote.phase === 'sending');
  const asking = $derived(voiceNote.phase === 'asking');

  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing || sending) return;
    // Escape es antes de lo que esté abierto encima.
    if (document.querySelector('dialog[open]')) return;
    const at = document.activeElement;
    const inside = !!root?.contains(at);
    // El cuadro de texto no se ve al grabar: quien edita no tiene el foco en él.
    if (editing && (inside || at === document.body)) onstopedit();
    // Tirar lo grabado, solo desde la propia barra.
    else if (!editing && inside) oncancel();
    else return;
    e.preventDefault();
  }

  const opened = performance.now();
  /** El botón sale donde estaba el del micrófono: un doble clic no cancela. */
  function onTrash(e: MouseEvent) {
    if (e.detail > 0 && performance.now() - opened < 500) return;
    oncancel();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="recorder" role="group" aria-label={t('Grabando un audio')} tabindex="-1" bind:this={root}>
  {#if asking}
    <span class="spinner"></span>
    <span class="grow">{t('Permite el micrófono para empezar a grabar…')}</span>
  {:else}
    <span class="dot" class:off={sending}></span>
    <span class="time">{formatClock(voiceNote.seconds)}</span>
    <span
      class="meter"
      role="meter"
      aria-label={t('Nivel del micrófono')}
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={Math.round(voiceNote.level * 100)}
    >
      <span class="fill" style:width="{voiceNote.level * 100}%"></span>
    </span>
    <!-- Siempre presente, para que el lector de pantalla lo diga al cambiar. La
         cuenta atrás se calla: hablaría cada segundo. -->
    <span class="ending" role="status">
      {#if sending}
        {t('Enviando…')}
      {:else if voiceNote.ending}
        {t('Queda menos de un minuto')}
        <span aria-hidden="true">({formatClock(voiceNote.left)})</span>
      {/if}
    </span>
  {/if}
  <button
    class="icon-btn"
    type="button"
    onclick={onTrash}
    disabled={sending}
    title={t('Cancelar (Esc)')}
    aria-label={t('Cancelar la grabación')}
  >
    <Icon name="trash" />
  </button>
  <button
    class="send"
    type="button"
    onclick={onsend}
    disabled={asking || sending || !voiceNote.long}
    title={t('Enviar audio')}
    aria-label={t('Enviar audio')}
  >
    {#if sending}<span class="spinner"></span>{:else}<Icon name="send" />{/if}
  </button>
</div>

<style>
  .recorder {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding-left: var(--s-3);
    color: var(--n-7);
  }
  /* El foco ya se ve en el borde de la barra. */
  .recorder:focus {
    outline: none;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .dot {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--danger);
  }
  .dot.off {
    background: var(--n-5);
  }
  @media (prefers-reduced-motion: no-preference) {
    .dot:not(.off) {
      animation: beat 1.4s var(--ease) infinite alternate;
    }
  }
  @keyframes beat {
    to {
      opacity: 0.35;
    }
  }
  .time {
    flex: none;
    min-width: 5ch;
    color: var(--n-8);
    font-variant-numeric: tabular-nums;
  }
  .meter {
    flex: 1;
    min-width: 0;
    height: 6px;
    border-radius: var(--r-full);
    background: var(--n-4);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
    transition: width var(--fast);
  }
  .ending {
    flex: none;
    color: var(--warning);
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
  }
  .icon-btn {
    flex: none;
    width: 38px;
    height: 38px;
  }
  .icon-btn:hover:not(:disabled) {
    background: var(--n-4);
    color: var(--danger);
  }
  .icon-btn:disabled {
    opacity: 0.5;
  }
  .send {
    flex: none;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: var(--r-sm);
    background: var(--primary);
    color: var(--on-primary);
    transition: background var(--fast);
  }
  .send:hover:not(:disabled) {
    background: var(--primary-hover);
  }
  .send:disabled {
    background: transparent;
    color: var(--n-5);
  }
</style>
