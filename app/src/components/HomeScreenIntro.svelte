<script lang="ts">
  // Solo en iPad y iPhone, y antes de crear el perfil: por qué conviene instalarla.
  import { t } from '../lib/i18n.svelte';
  import { forThisDevice } from '../lib/device';
  import { rememberRisk } from '../lib/homeScreen';

  let { oncontinue }: { oncontinue: () => void } = $props();

  function go() {
    rememberRisk();
    oncontinue();
  }
</script>

<main>
  <section>
    <span class="brand">friendzz</span>
    <h1>{t('Antes de empezar, añade friendzz a la pantalla de inicio')}</h1>
    <p>
      {forThisDevice(t('Tu perfil y tus conversaciones se guardan solo en este iPad. Si pasas más de una semana sin entrar, el navegador puede borrarlos. Desde la pantalla de inicio, eso no pasa.'))}
    </p>
    <ol>
      <li>{t('Pulsa Compartir en el navegador.')}</li>
      <li>{t('Elige «Añadir a pantalla de inicio».')}</li>
      <li>{t('Abre friendzz desde su icono nuevo y crea ahí tu perfil.')}</li>
    </ol>
    <p>
      {t('Hazlo antes de crear el perfil: la de la pantalla de inicio empieza de cero y no se lleva nada de este navegador.')}
    </p>
    <button class="btn quiet" onclick={go}>{t('Continuar sin añadirla')}</button>
  </section>
</main>

<style>
  main {
    height: 100%;
    display: grid;
    place-items: center;
    padding: var(--s-5);
    overflow: auto;
    background: var(--canvas);
  }
  section {
    width: min(520px, 100%);
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    padding: var(--s-6);
    border: 1px solid var(--line);
    border-radius: var(--r-xl);
    background: var(--panel);
    animation: rise-in var(--enter-slow);
  }
  .brand {
    color: var(--accent);
    font-weight: var(--w-strong);
    letter-spacing: 0.02em;
  }
  h1 {
    font-size: var(--t-xl);
  }
  ol {
    margin: 0;
    padding-left: var(--s-5);
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    color: var(--n-8);
  }
</style>
