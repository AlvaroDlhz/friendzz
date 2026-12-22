<script lang="ts">
  // Mientras arranca el motor. Casi siempre es un instante y basta la ruedita;
  // si tarda, se dice que sigue en marcha, sin cifras: ahí no hay avance que medir.
  // Y si tarda mucho, casi siempre por una descarga atascada, se deja reintentar.
  // La primera vez con una versión que guarda los datos de otra forma, el motor
  // los convierte antes de abrir y puede tardar: entonces se cuenta qué pasa y
  // por dónde va. Ahí solo se deja reintentar si el avance se para de verdad:
  // recargar corta a medias la tanda que se esté convirtiendo.
  import { onMount } from 'svelte';
  import { onUpdating } from '../lib/api';
  import { about } from '../lib/device';
  import { i18n, t } from '../lib/i18n.svelte';
  import { retryStart } from '../lib/landing';

  /** Lo que se espera antes de explicarlo, para que lo breve no parpadee. */
  const WAIT = 1000;
  /** Sin nada que convertir: cuándo se dice que se prepara, y que la primera vez tarda más. */
  const SLOW = 2000;
  const SLOWER = 5000;
  /** Sin nada que convertir y sin haber abierto: algo se ha atascado. */
  const STUCK = 20_000;
  /** Convirtiendo, el motor avisa cada 500 mensajes: tanto silencio es que se ha parado. */
  const STALLED = 60_000;
  /** Al prepararse y al rematar no avisa, y recargar le haría repetir ese paso: más margen. */
  const STALLED_BLIND = 300_000;

  /** `first`: en este navegador no se había abierto nunca. */
  let { first = false }: { first?: boolean } = $props();

  let done = $state(0);
  let total = $state(0);
  let shown = $state(false);
  let slow = $state(false);
  let slower = $state(false);
  let stuck = $state(false);

  const part = $derived(total > 0 ? Math.min(1, done / total) : 0);
  /** Con `total` a cero, el motor se prepara y aún no hay avance que medir. */
  const starting = $derived(total === 0);
  /** Convertido todo, el motor aún remata y abre: tampoco se puede medir. */
  const finishing = $derived(total > 0 && done >= total);
  // Hacia abajo: el 100 % solo sale cuando está todo.
  const percent = $derived(
    new Intl.NumberFormat(i18n.locale, { style: 'percent' }).format(Math.floor(part * 100) / 100),
  );
  /** Para el lector de pantalla, de cuarto en cuarto: si no, leería cada paso. */
  const spoken = $derived(Math.floor(part * 4) * 25);

  onMount(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const waits = [
      setTimeout(() => (slow = true), SLOW),
      setTimeout(() => (slower = true), SLOWER),
    ];
    let alarm: ReturnType<typeof setTimeout> | undefined;
    const watch = (silence: number) => {
      clearTimeout(alarm);
      stuck = false;
      alarm = setTimeout(() => (stuck = true), silence);
    };
    watch(STUCK);
    const stop = onUpdating((d, all) => {
      watch(all > 0 && d < all ? STALLED : STALLED_BLIND);
      done = d;
      total = all;
      // Hay datos que convertir: enseguida se explica eso, no lo otro.
      waits.forEach(clearTimeout);
      timer ??= setTimeout(() => (shown = true), WAIT);
    });
    return () => {
      stop();
      clearTimeout(alarm);
      waits.forEach(clearTimeout);
      clearTimeout(timer);
    };
  });
</script>

{#snippet retry()}
  <button class="btn quiet wait" onclick={retryStart}>{t('Reintentar')}</button>
  {#if about()}
    <p class="wait">{t('Si sigue igual, haz una captura de esta pantalla.')}</p>
    <p class="about">{about()}</p>
  {/if}
{/snippet}

<main class:shown class:stuck>
  <!-- Está desde el principio, vacío: así el lector lee cada texto al aparecer, y una vez. -->
  <div class="text" role="status" aria-atomic="false">
    {#if shown}
      <h1 id="updating-title">{t('Estamos preparando tus datos para la versión nueva')}</h1>
      <p>{t('Solo pasa una vez. Es mejor no cerrar esta pestaña; si la cierras, seguirá donde iba al volver.')}</p>
    {:else if stuck}
      <p class="wait">
        {t('Está tardando más de lo normal. Si tu conexión es lenta, espera un poco más. Si no avanza, reintenta: no se borra nada.')}
      </p>
      {@render retry()}
    {:else}
      {#if slow}<p class="wait">{t('Preparando friendzz…')}</p>{/if}
      {#if slower && first}<p class="wait">{t('La primera vez tarda un poco más.')}</p>{/if}
    {/if}
  </div>
  {#if shown}
    <div class="progress">
      <div
        class="bar"
        role="progressbar"
        aria-labelledby="updating-title"
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={starting || finishing ? undefined : spoken}
      >
        <span style:transform="scaleX({part})"></span>
      </div>
      <p class="count" aria-hidden="true">
        {#if starting}
          <span class="spinner"></span>
        {:else if finishing}
          <span class="spinner"></span>{t('Últimos pasos…')}
        {:else}
          {percent}
        {/if}
      </p>
    </div>
    <!-- Aparte del texto de arriba: así el lector lee solo esto al aparecer. -->
    <div class="text" role="status" aria-atomic="false">
      {#if stuck}
        <p class="wait">{t('Lleva un rato sin avanzar. Puedes esperar o reintentar: seguirá donde iba y no se borra nada.')}</p>
        {@render retry()}
      {/if}
    </div>
  {:else}
    <span class="spinner"></span>
  {/if}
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
  .shown > * {
    animation: fade-in var(--enter-slow);
  }
  .text {
    max-width: 46ch;
  }
  /* Debajo de la ruedita y sin ocupar sitio: al salir el texto, ella no se mueve. */
  main:not(.shown) .text {
    position: absolute;
    top: calc(50% + var(--s-5));
    left: 0;
    right: 0;
    max-width: none;
    padding: 0 var(--s-6);
  }
  /* Un teléfono apaisado no tiene sitio debajo: el aviso se centra entero. */
  @media (max-height: 480px) {
    main.stuck:not(.shown) .text {
      position: static;
      order: 1;
    }
  }
  /* Despacio: si la app abre justo entonces, no llega a verse un parpadeo. Con
     menos movimiento también, porque solo cambia la opacidad. */
  .wait {
    animation: fade-in calc(var(--d-slow) * 3) linear !important;
  }
  h1 {
    font-size: var(--t-xl);
    text-wrap: balance;
  }
  .text p {
    margin-top: var(--s-2);
    color: var(--n-6);
    font-size: var(--t-sm);
    text-wrap: pretty;
  }
  main:not(.shown) .text p {
    max-width: 46ch;
    margin-inline: auto;
  }
  .text .btn {
    margin-top: var(--s-4);
  }
  .about {
    overflow-wrap: anywhere;
    user-select: text;
  }
  .progress {
    width: min(100%, var(--sidebar-w));
    /* En teléfono esa medida es toda la pantalla. */
    max-width: 46ch;
    margin-top: var(--s-5);
  }
  .bar {
    height: var(--s-1);
    border-radius: var(--r-full);
    background: var(--n-3);
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
    transform-origin: left;
    transition: transform var(--d-slow) linear;
  }
  .count {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    min-height: var(--s-5);
    margin-top: var(--s-2);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-variant-numeric: tabular-nums;
  }
  .count .spinner {
    width: var(--s-3);
    height: var(--s-3);
  }
</style>
