<script lang="ts">
  // Avisos de la cuenta arriba del todo, como el de versión nueva: apuntar
  // las 12 palabras y, más adelante, que se ha añadido un dispositivo.
  import { t } from '../lib/i18n.svelte';
  import { account, ago } from '../lib/account.svelte';
  import Icon from './Icon.svelte';

  const added = $derived(
    account.added ? account.devices.find((d) => d.id === account.added!.device && !d.revoked) : undefined,
  );
</script>

{#if added && account.added}
  <div class="banner alert" role="alert">
    <Icon name="laptop" size={16} />
    <span class="text">
      <strong>{t('Se ha añadido un dispositivo a tu cuenta:')}</strong>
      {t('{browser}, {when}.', { browser: added.browser, when: ago(account.added.at) })}
    </span>
    <button class="quiet-act" onclick={() => (account.added = null)}>{t('He sido yo')}</button>
    <button class="act danger" onclick={() => (account.dialog = { kind: 'remove', device: added.id })}>
      {t('No he sido yo')}
    </button>
  </div>
{:else if account.nag}
  <div class="banner" role="status">
    <Icon name="key" size={16} />
    <span class="text">
      <strong>{t('Apunta tus 12 palabras.')}</strong>
      {t('Sin ellas no podrás añadir otro dispositivo ni borrar tus servidores.')}
    </span>
    <button class="act" onclick={() => (account.dialog = { kind: 'phrase' })}>
      {t('Apuntarlas ahora')}
    </button>
    <button
      class="close"
      onclick={() => account.snooze()}
      title={t('Esconder hasta mañana')}
      aria-label={t('Esconder hasta mañana')}
    >
      <Icon name="x" size={16} />
    </button>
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
    color: var(--accent);
    animation: fade-in var(--enter);
    font-size: var(--t-xs);
  }
  .banner.alert {
    background: color-mix(in srgb, var(--warning) 14%, transparent);
    color: var(--warning);
  }
  .act.danger {
    background: var(--danger);
    color: var(--on-danger);
  }
  .act.danger:hover {
    background: var(--danger-hover);
  }
  .quiet-act {
    flex: none;
    margin-left: auto;
    height: 28px;
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-8);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    white-space: nowrap;
    transition: background var(--fast);
  }
  .quiet-act:hover {
    background: var(--n-3);
  }
  .text {
    min-width: 0;
    color: var(--n-7);
  }
  .text strong {
    color: var(--n-8);
    font-weight: var(--w-strong);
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
  .act:hover {
    background: var(--primary-hover);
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
</style>
