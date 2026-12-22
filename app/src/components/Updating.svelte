<script lang="ts">
  // Mientras arranca el motor. Casi siempre es un instante y basta la ruedita;
  // si tarda, se dice que sigue en marcha y, si tarda mucho, se deja reintentar.
  import { onMount } from 'svelte';
  import { about } from '../lib/device';
  import { t } from '../lib/i18n.svelte';
  import { retryStart } from '../lib/landing';

  /** Cuándo se dice que se prepara, y que la primera vez tarda más. */
  const SLOW = 2000;
  const SLOWER = 5000;
  /** Sin haber abierto: algo se ha atascado, casi siempre una descarga. */
  const STUCK = 20_000;

  /** `first`: en este navegador no se había abierto nunca. */
  let { first = false }: { first?: boolean } = $props();

  let slow = $state(false);
  let slower = $state(false);
  let stuck = $state(false);

  onMount(() => {
    const waits = [
      setTimeout(() => (slow = true), SLOW),
      setTimeout(() => (slower = true), SLOWER),
      setTimeout(() => (stuck = true), STUCK),
    ];
    return () => waits.forEach(clearTimeout);
  });
</script>

<main class:stuck>
  <!-- Está desde el principio, vacío: así el lector lee cada texto al aparecer, y una vez. -->
  <div class="text" role="status" aria-atomic="false">
    {#if !stuck}
      {#if slow}<p class="wait">{t('Preparando friendzz…')}</p>{/if}
      {#if slower && first}<p class="wait">{t('La primera vez tarda un poco más.')}</p>{/if}
    {:else}
      <p class="wait">
        {t('Está tardando más de lo normal. Si tu conexión es lenta, espera un poco más. Si no avanza, reintenta: no se borra nada.')}
      </p>
      <button class="btn quiet wait" onclick={retryStart}>{t('Reintentar')}</button>
      {#if about()}
        <p class="wait">{t('Si sigue igual, haz una captura de esta pantalla.')}</p>
        <p class="about">{about()}</p>
      {/if}
    {/if}
  </div>
  <span class="spinner"></span>
</main>

<style>
  main {
    position: relative;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: var(--s-6);
    text-align: center;
  }
  /* Debajo de la ruedita y sin ocupar sitio: al salir el texto, ella no se mueve. */
  .text {
    position: absolute;
    top: calc(50% + var(--s-5));
    left: 0;
    right: 0;
    padding: 0 var(--s-6);
  }
  /* Un teléfono apaisado no tiene sitio debajo: el aviso se centra entero. */
  @media (max-height: 480px) {
    .stuck .text {
      position: static;
      order: 1;
    }
  }
  /* Despacio: si la app abre justo entonces, no llega a verse un parpadeo. Con
     menos movimiento también, porque solo cambia la opacidad. */
  .wait {
    animation: fade-in calc(var(--d-slow) * 3) linear !important;
  }
  .text p {
    max-width: 46ch;
    margin: var(--s-2) auto 0;
    color: var(--n-6);
    font-size: var(--t-sm);
    text-wrap: pretty;
  }
  .text .btn {
    margin-top: var(--s-4);
  }
  .about {
    overflow-wrap: anywhere;
    user-select: text;
  }
</style>
