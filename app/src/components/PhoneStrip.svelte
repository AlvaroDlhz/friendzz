<script lang="ts">
  // En teléfono, una franja arriba con lo que hay que saber ya: que no hay
  // conexión, que se vuelve de una pausa, o la llamada en marcha.
  import { onMount } from 'svelte';
  import { t } from '../lib/i18n.svelte';
  import { phone } from '../lib/phone.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  /** Menos de esto en segundo plano no se nota. */
  const PAUSE_MS = 45_000;
  const SHOWN_MS = 9000;

  let offline = $state(!navigator.onLine);
  let resumed = $state(false);

  onMount(() => {
    let left = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const look = () => {
      if (document.visibilityState === 'hidden') {
        left = Date.now();
        return;
      }
      if (!left || Date.now() - left < PAUSE_MS) return;
      left = 0;
      resumed = true;
      clearTimeout(timer);
      timer = setTimeout(() => (resumed = false), SHOWN_MS);
      // Lo que llegó mientras tanto pudo no contarse.
      void app.refresh().catch(() => {});
    };
    const net = () => (offline = !navigator.onLine);
    document.addEventListener('visibilitychange', look);
    addEventListener('online', net);
    addEventListener('offline', net);
    return () => {
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', look);
      removeEventListener('online', net);
      removeEventListener('offline', net);
    };
  });

  const call = $derived(app.voice.current);
  const quiet = $derived(!!call && (call.muted || call.deafened));
  const act = (action: Promise<void>) => action.catch((e) => app.notify(errorText(e), 'error'));
</script>

<div role="status">
  {#if offline}
    <p class="note warn"><Icon name="alert" size={16} /> {t('Sin conexión a internet. Lo que escribas se guarda aquí y saldrá cuando vuelva.')}</p>
  {:else if resumed}
    <p class="note">{t('friendzz estaba en pausa. Los mensajes pendientes pueden tardar unos segundos en llegar.')}</p>
  {/if}
</div>
<!-- En los canales están todos los botones de la llamada, al pie. -->
{#if call && phone.screen !== 'channels'}
  <div class="call" role="group" aria-label={t('Voz conectada')}>
    <span class="where" class:warn={!!call.error}>
      {call.error ? t('Voz con problemas') : (app.voiceLabel?.channel ?? t('Canal de voz'))}
    </span>
    <button
      class:off={quiet}
      onclick={() => act(app.setVoice({ muted: !quiet }))}
      aria-pressed={quiet}
      aria-label={quiet ? t('Activar micrófono') : t('Silenciar micrófono')}
    >
      <Icon name={quiet ? 'micOff' : 'mic'} size={20} />
    </button>
    <button class="off" onclick={() => act(app.leaveVoice())} aria-label={t('Salir del canal de voz')}>
      <Icon name="hangUp" size={20} />
    </button>
  </div>
{/if}

<style>
  .note {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-2) var(--s-4);
    border-bottom: 1px solid var(--line);
    background: var(--raised);
    color: var(--n-7);
    line-height: 1.35;
  }
  .note :global(svg) {
    flex: none;
    color: var(--warning);
  }
  .call {
    flex: none;
    display: flex;
    align-items: center;
    padding-left: var(--s-4);
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }
  .where {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--success);
    font-weight: var(--w-strong);
  }
  .where.warn {
    color: var(--warning);
  }
  .call button {
    flex: none;
    display: grid;
    place-items: center;
    width: 52px;
    height: 48px;
    color: var(--n-7);
  }
  .call .off {
    color: var(--danger);
  }
</style>
