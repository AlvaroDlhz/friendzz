<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { inTauri } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { updates } from '../lib/update.svelte';
  import Icon from './Icon.svelte';

  const offer = $derived(
    updates.available && updates.dismissed !== updates.available.version
      ? updates.available
      : null,
  );
  const percent = $derived(
    updates.progress === null ? null : Math.round(updates.progress * 100),
  );
</script>

{#if updates.installing}
  <div class="banner" role="status">
    <span class="spinner small"></span>
    <span class="text">
      {percent === null
        ? t('Descargando la versión nueva… friendzz se reiniciará solo.')
        : t('Descargando la versión nueva · {percent} %. friendzz se reiniciará solo.', { percent })}
    </span>
  </div>
{:else if offer}
  <div class="banner" role="status">
    <Icon name="download" size={16} />
    <span class="text">
      {#if updates.error}
        {updates.error}
      {:else if app.outdated}
        {t(
          'Hay una versión nueva de friendzz ({version}). La necesitas para ver todo lo que envían los demás.',
          { version: offer.version },
        )}
      {:else}
        {t('Hay una versión nueva de friendzz ({version}).', { version: offer.version })}
      {/if}
    </span>
    <button class="act" onclick={() => updates.install()}>
      {updates.error ? t('Reintentar') : t('Actualizar y reiniciar')}
    </button>
    {#if app.voice.current}<span class="note">{t('Cortará la llamada de voz')}</span>{/if}
    <button
      class="close"
      onclick={() => (updates.dismissed = offer.version)}
      title={t('Ahora no')}
      aria-label={t('Ahora no')}
    >
      <Icon name="x" size={16} />
    </button>
  </div>
{:else if app.outdated}
  <div class="banner warn" role="status">
    <Icon name="download" size={16} />
    <span class="text">
      <!-- No se sabe si viene de una versión más nueva o de otra app compatible:
           el texto cubre los dos casos sin pedir actualizar a la fuerza. -->
      {t('Te ha llegado algo que esta versión no reconoce. Puede venir de una versión más nueva de friendzz o de otra app compatible.')}
      {#if !inTauri}{t('Recarga la página para tener la última versión.')}{/if}
    </span>
    {#if !inTauri}
      <button class="act" onclick={() => location.reload()}>{t('Recargar')}</button>
    {:else if updates.enabled}
      <button class="act" onclick={() => updates.check(true)} disabled={updates.checking}>
        {updates.checking ? t('Buscando…') : t('Buscar actualización')}
      </button>
    {/if}
  </div>
{/if}

<style>
  .banner {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    min-height: 36px;
    padding: var(--s-1) var(--s-3);
    border-bottom: 1px solid var(--line);
    background: var(--raised);
    color: var(--n-7);
    animation: fade-in var(--enter);
    font-size: var(--t-xs);
  }
  .banner.warn {
    background: color-mix(in srgb, var(--warning) 14%, transparent);
    color: var(--warning);
  }
  .text {
    min-width: 0;
    color: var(--n-8);
  }
  .note {
    color: var(--n-6);
    white-space: nowrap;
  }
  .act {
    flex: none;
    height: 28px;
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    background: var(--primary);
    color: var(--on-primary);
    transition: background var(--fast);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    white-space: nowrap;
  }
  .warn .act {
    background: var(--warning);
  }
  .act:hover:not(:disabled) {
    background: var(--primary-hover);
  }
  .act:disabled {
    opacity: 0.6;
  }
  .close {
    flex: none;
    margin-left: auto;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    transition:
      background var(--fast),
      color var(--fast);
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .close:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .spinner.small {
    width: 14px;
    height: 14px;
  }
</style>
