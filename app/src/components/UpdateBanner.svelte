<script lang="ts">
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
      Descargando la versión nueva{percent === null ? '…' : ` · ${percent} %`}. friendzz se
      reiniciará solo.
    </span>
  </div>
{:else if offer}
  <div class="banner" role="status">
    <Icon name="download" size={16} />
    <span class="text">
      {#if updates.error}
        {updates.error}
      {:else if app.outdated}
        Hay una versión nueva de friendzz ({offer.version}). La necesitas para ver todo lo que
        envían los demás.
      {:else}
        Hay una versión nueva de friendzz ({offer.version}).
      {/if}
    </span>
    <button class="act" onclick={() => updates.install()}>
      {updates.error ? 'Reintentar' : 'Actualizar y reiniciar'}
    </button>
    {#if app.voice.current}<span class="note">Cortará la llamada de voz</span>{/if}
    <button
      class="close"
      onclick={() => (updates.dismissed = offer.version)}
      title="Ahora no"
      aria-label="Ahora no"
    >
      <Icon name="x" size={16} />
    </button>
  </div>
{:else if app.outdated}
  <div class="banner warn" role="status">
    <Icon name="download" size={16} />
    <span class="text">
      Alguien usa una versión más nueva de friendzz. Actualiza para ver todo lo que envía.
    </span>
    {#if updates.enabled}
      <button class="act" onclick={() => updates.check(true)} disabled={updates.checking}>
        {updates.checking ? 'Buscando…' : 'Buscar actualización'}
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
    background: var(--accent-soft);
    color: var(--accent);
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
    height: 26px;
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    background: var(--accent);
    color: var(--n-0);
    font-size: var(--t-xs);
    font-weight: 600;
    white-space: nowrap;
  }
  .warn .act {
    background: var(--warning);
  }
  .act:hover:not(:disabled) {
    filter: brightness(1.08);
  }
  .act:disabled {
    opacity: 0.6;
  }
  .close {
    flex: none;
    margin-left: auto;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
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
