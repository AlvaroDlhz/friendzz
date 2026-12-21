<script lang="ts">
  // Este navegador ya no es parte de la cuenta: se quitó desde aquí o desde
  // otro dispositivo. Con el motor, lo que había aquí ya se ha borrado.
  import { dateFormat, t } from '../lib/i18n.svelte';
  import { account } from '../lib/account.svelte';
  import Icon from './Icon.svelte';

  const when = $derived(
    account.removedHere
      ? dateFormat({ day: 'numeric', month: 'long', hour: '2-digit', minute: '2-digit' }).format(account.removedHere.at)
      : '',
  );

  function join() {
    account.removedHere = null;
    account.joining = true;
  }
</script>

<main>
  <div class="card" role="alert">
    <span class="badge"><Icon name="laptop" size={22} /></span>
    <h1>{t('Este navegador ya no es parte de tu cuenta')}</h1>
    <p>
      {#if account.removedHere?.fromHere}
        {t('Lo quitaste tú el {date}.', { date: when })}
      {:else}
        {t('Se quitó desde otro de tus dispositivos el {date}.', { date: when })}
      {/if}
      {t('Tus conversaciones y archivos de aquí se han borrado. En tus otros dispositivos sigue todo.')}
    </p>
    <p class="hint">
      {t('Si fue un error, puedes volver a añadirlo desde otro de tus dispositivos, en Ajustes › Cuenta y dispositivos.')}
    </p>
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn primary" onclick={join} autofocus>{t('Volver a añadirlo con un código')}</button>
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
    gap: var(--s-3);
    padding: var(--s-6);
    border: 1px solid var(--line);
    border-radius: var(--r-xl);
    background: var(--panel);
    animation: rise-in var(--enter-slow);
  }
  .badge {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: var(--r-md);
    background: var(--n-2);
    color: var(--n-7);
  }
  h1 {
    margin: var(--s-1) 0 0;
    font-size: var(--t-xl);
  }
  p {
    margin: 0;
    color: var(--n-7);
  }
  .hint {
    font-size: var(--t-sm);
  }
  .btn {
    align-self: flex-start;
    margin-top: var(--s-2);
  }
</style>
