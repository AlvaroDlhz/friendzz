<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { call } from '../lib/api';
  import { app, message as errorText } from '../lib/state.svelte';

  let name = $state('');
  let error = $state('');
  let busy = $state(false);

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy) return;
    busy = true;
    error = '';
    try {
      await call('setName', { name: name.trim() });
      if (app.me) app.me = { ...app.me, name: name.trim() };
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<main>
  <form onsubmit={submit}>
    <span class="brand">friendzz</span>
    <h1>{t('¿Cómo quieres que te vean?')}</h1>
    <p class="lead">
      {t('No hay cuentas ni contraseñas: tu identidad se acaba de crear en este equipo y aquí se queda.')}
    </p>
    <div class="field">
      <label for="name">{t('Tu nombre')}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="name"
        class="input"
        bind:value={name}
        maxlength="64"
        placeholder="Álvaro"
        autocomplete="off"
        autofocus
      />
      {#if error}<p class="error">{error}</p>{/if}
      <p class="hint">{t('Podrás cambiarlo cuando quieras.')}</p>
    </div>
    <button class="btn primary" type="submit" disabled={!name.trim() || busy}>{t('Empezar')}</button>
  </form>
</main>

<style>
  main {
    height: 100%;
    display: grid;
    place-items: center;
    padding: var(--s-5);
    background: var(--canvas);
  }
  form {
    padding: var(--s-6);
    border: 1px solid var(--line);
    border-radius: var(--r-xl);
    background: var(--panel);
    animation: rise-in var(--enter-slow);
    width: min(440px, 100%);
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .brand {
    color: var(--accent);
    font-weight: var(--w-strong);
    letter-spacing: 0.02em;
  }
  h1 {
    font-size: var(--t-xl);
  }
  .lead {
    color: var(--n-6);
    margin-bottom: var(--s-2);
  }
</style>
