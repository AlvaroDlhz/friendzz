<script lang="ts">
  // En teléfono, y hasta que se lea: cerrada, friendzz no recibe nada. En una
  // computadora se deja abierta; aquí el sistema la para al cambiar de app.
  import { t } from '../lib/i18n.svelte';

  const SEEN = 'friendzz.avisoTelefono';
  let show = $state(read());

  function read(): boolean {
    try {
      return localStorage.getItem(SEEN) === null;
    } catch {
      return true;
    }
  }
  function close() {
    show = false;
    try {
      localStorage.setItem(SEEN, '1');
    } catch {
      // Sin dónde apuntarlo, vuelve a salir otro día.
    }
  }
</script>

{#if show}
  <section class="phone-note" aria-labelledby="phone-note">
    <h2 id="phone-note">{t('Los mensajes llegan con friendzz abierto')}</h2>
    <p>
      {t('Si cierras el navegador o cambias de app, no llegan mensajes ni avisos. Al volver, los pendientes llegan cuando esté conectado alguien que los tenga.')}
    </p>
    <button class="btn quiet" onclick={close}>{t('Entendido')}</button>
  </section>
{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-4);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
  }
  h2 {
    font-size: var(--t-md);
  }
  p {
    color: var(--n-6);
  }
  .btn {
    align-self: flex-start;
    margin-top: var(--s-1);
  }
</style>
