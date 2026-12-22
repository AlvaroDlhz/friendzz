<script lang="ts">
  // Solo en iPad y con el perfil ya creado en el navegador: se avisa del
  // riesgo sin empujar a instalarla, porque allí no estaría este perfil.
  import { t } from '../lib/i18n.svelte';
  import { dataAtRisk, rememberRisk, riskSeen } from '../lib/homeScreen';
  import Icon from './Icon.svelte';

  let show = $state(!riskSeen() && dataAtRisk());

  function close() {
    rememberRisk();
    show = false;
  }
</script>

{#if show}
  <div class="banner" role="status">
    <Icon name="alert" size={16} />
    <span class="text">
      <strong>{t('Entra en friendzz al menos una vez por semana.')}</strong>
      {t('Si no, este navegador puede borrar tu perfil y tus conversaciones. Si la añades a la pantalla de inicio, allí tendrás un perfil nuevo. Este se queda aquí y también puede borrarse si dejas de entrar por el navegador.')}
    </span>
    <button class="act" onclick={close}>{t('Entendido')}</button>
  </div>
{/if}

<style>
  .banner {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border-bottom: 1px solid var(--line);
    background: var(--raised);
    color: var(--warning);
    animation: fade-in var(--enter);
    font-size: var(--t-sm);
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
    margin-left: auto;
    height: var(--control);
    padding: 0 var(--s-3);
    border-radius: var(--r-sm);
    background: var(--primary);
    color: var(--on-primary);
    font-weight: var(--w-strong);
    white-space: nowrap;
  }
  .act:hover {
    background: var(--primary-hover);
  }
</style>
