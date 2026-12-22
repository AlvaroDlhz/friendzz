<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n, t } from '../lib/i18n.svelte';
  import { tablet } from '../lib/tablet.svelte';
  import Icon from './Icon.svelte';
  import SponsorHeart from './SponsorHeart.svelte';

  let { onenter }: { onenter: () => void } = $props();

  const PROJECT = 'https://github.com/AlvaroDlhz/friendzz';
  const GUIDE = `${PROJECT}/blob/main/docs/how-it-works.md`;
  const SPONSOR = 'https://github.com/sponsors/AlvaroDlhz';

  // Solo hay vídeo en español e inglés; los demás idiomas ven el inglés.
  // La imagen fija es su primer fotograma: se ve al instante y el bucle
  // termina en ella.
  const demo = $derived(`${import.meta.env.BASE_URL}portada/demo-${i18n.locale === 'es' ? 'es' : 'en'}`);

  // Con «reducir movimiento» en el sistema, solo la imagen fija.
  const motion = matchMedia('(prefers-reduced-motion: reduce)');
  let still = $state(motion.matches);
  $effect(() => {
    const change = () => (still = motion.matches);
    motion.addEventListener('change', change);
    return () => motion.removeEventListener('change', change);
  });

  // El vídeo entra cuando la página ya ha cargado, para no frenar nada.
  let loaded = $state(false);
  onMount(() => {
    const go = () => (loaded = true);
    if (document.readyState === 'complete') go();
    else addEventListener('load', go, { once: true });
    return () => removeEventListener('load', go);
  });

  const points = $derived([
    {
      icon: 'lock',
      title: t('Cifrada'),
      text: t('Las conexiones y lo que se guarda van cifrados. Solo los miembros leen lo que se escribe.'),
    },
    {
      icon: 'users',
      title: t('Sin servidor central'),
      text: t('Los mensajes viajan entre los equipos de quienes hablan. Ninguna empresa los guarda.'),
    },
    {
      icon: 'code',
      title: t('De código abierto'),
      text: t('Cualquiera puede leer cómo funciona y comprobarlo.'),
    },
    {
      icon: 'home',
      title: t('Todo en tu navegador'),
      text: t('Tu identidad y tus conversaciones se quedan en este navegador, no en la nube.'),
    },
  ]);

  let enter: HTMLButtonElement | undefined = $state();
  // El foco empieza en «Abrir friendzz», arriba: con Intro ya se pasa.
  // En teléfono no hay Intro, y el marco del foco sobraría.
  $effect(() => {
    if (!tablet.phone) enter?.focus();
  });

  // ── Casos de uso ──────────────────────────────────────────────────────
  // Cuatro públicos con una captura real cada uno. Solo lo que existe hoy:
  // tareas, calendario y wiki son de servidores, no de notas ni de mensajes
  // directos.
  const cases = $derived([
    {
      id: 'amigos',
      icon: 'users',
      title: t('Grupos de amigos'),
      text: t('Chat, llamadas y encuestas para decidir. El plan, dibujado en un tablero que ve todo el grupo.'),
      alt: t('El tablero de un grupo de amigos con la ruta de una caminata dibujada'),
    },
    {
      id: 'equipos',
      icon: 'tasks',
      title: t('Equipos pequeños'),
      text: t('Canales, tareas, calendario y wiki en un mismo sitio, sin una empresa en medio. Cada tarea tiene a alguien a cargo.'),
      alt: t('La lista de tareas de un equipo pequeño, cada una con su responsable'),
    },
    {
      id: 'codigo',
      icon: 'code',
      title: t('Proyectos de código abierto'),
      text: t('Un servidor para coordinarse y una wiki que escriben entre todos, con la guía para quien llega.'),
      alt: t('Una página de la wiki de un proyecto de código abierto que explica cómo colaborar'),
    },
    {
      id: 'ti',
      icon: 'notes',
      title: t('Para ti'),
      text: t('Notas privadas para apuntes, enlaces y archivos, y un tablero propio. Solo las ves tú.'),
      alt: t('Las notas privadas, con apuntes que solo ve quien las escribe'),
    },
  ]);
  let chosen = $state(0);
  const shots = $derived((id: string) => `${import.meta.env.BASE_URL}portada/caso-${id}-${i18n.locale === 'es' ? 'es' : 'en'}.webp`);

  // Las capturas se piden solo al acercarse a la sección, para no frenar la
  // primera pantalla.
  let section: HTMLElement | undefined = $state();
  let near = $state(false);
  $effect(() => {
    if (!section || near) return;
    // La sección empieza justo al pie de la primera pantalla: tocar el borde
    // ya cuenta como «a la vista», así que se espera a que asome un poco.
    const seen = new IntersectionObserver((e) => e.some((x) => x.intersectionRatio > 0) && (near = true), {
      threshold: 0.01,
    });
    seen.observe(section);
    return () => seen.disconnect();
  });

  // Pestañas verticales: flechas arriba y abajo, Inicio y Fin.
  const tabs: HTMLButtonElement[] = $state([]);
  function move(e: KeyboardEvent) {
    const last = cases.length - 1;
    const to =
      e.key === 'ArrowDown' ? (chosen === last ? 0 : chosen + 1)
      : e.key === 'ArrowUp' ? (chosen === 0 ? last : chosen - 1)
      : e.key === 'Home' ? 0
      : e.key === 'End' ? last
      : -1;
    if (to < 0) return;
    e.preventDefault();
    chosen = to;
    tabs[to]?.focus();
  }

  // La flecha de abajo lleva a la sección; sin animación si se pidió reducir
  // el movimiento.
  function down(e: MouseEvent) {
    e.preventDefault();
    section?.scrollIntoView({ behavior: still ? 'auto' : 'smooth' });
    tabs[chosen]?.focus({ preventScroll: true });
  }
</script>

<main>
  <header>
    <span class="brand"><img src="{import.meta.env.BASE_URL}icon.png" alt="" width="64" height="64" />friendzz</span>
    <nav aria-label={t('Más información')}>
      {#each [[GUIDE, t('Cómo funciona')], [PROJECT, t('Código en GitHub')]] as [href, label] (href)}
        <a {href} target="_blank" rel="noopener noreferrer">
          {label}<Icon name="external" size={14} /><span class="hidden">{t('(se abre en una pestaña nueva)')}</span>
        </a>
      {/each}
      <!-- El único botón para entrar: arriba, siempre a la vista. -->
      <button class="btn primary small" bind:this={enter} onclick={onenter}>{t('Abrir friendzz')}</button>
      <!-- «Sponsor» se queda en inglés, como en GitHub; la explicación va traducida. -->
      <a class="btn quiet small sponsor" href={SPONSOR} target="_blank" rel="noopener noreferrer" title={t('Apoyar friendzz en GitHub Sponsors')}>
        <SponsorHeart />Sponsor<span class="hidden">: {t('Apoyar friendzz en GitHub Sponsors')} {t('(se abre en una pestaña nueva)')}</span>
      </a>
    </nav>
  </header>

  <!-- La primera pantalla, tal cual; abajo, una señal de que hay más. -->
  <div class="first">
    <section class="hero">
      <div class="copy">
        <h1>{t('Habla con tu gente sin que nadie más escuche.')}</h1>
        <p class="lead">
          {t('friendzz es una alternativa a Discord: servidores, canales, mensajes y llamadas, sin una empresa en medio.')}
        </p>
        <ul class="points">
          {#each points as p (p.icon)}
            <li>
              <span class="icon"><Icon name={p.icon} size={18} /></span>
              <div>
                <h2>{p.title}</h2>
                <p>{p.text}</p>
              </div>
            </li>
          {/each}
        </ul>
      </div>

      <figure class="shot">
        {#if tablet.phone}
          <!-- La de computadora no se leería, y el vídeo gastaría datos. -->
          <img
            src="{import.meta.env.BASE_URL}portada/telefono-{i18n.locale === 'es' ? 'es' : 'en'}.webp"
            width="780"
            height="1040"
            alt={t('Un canal de friendzz en un teléfono, con mensajes')}
          />
        {:else if loaded && !still}
          {#key demo}
            <video
              autoplay
              muted
              loop
              playsinline
              disablepictureinpicture
              poster="{demo}.webp"
              width="1440"
              height="940"
              aria-label={t('friendzz en marcha: llegan mensajes, se vota en una encuesta y se comparte una foto')}
            >
              <source src="{demo}.webm" type={'video/webm; codecs="av01.0.08M.08"'} />
              <source src="{demo}.mp4" type="video/mp4" />
            </video>
          {/key}
        {:else}
          <img
            src="{demo}.webp"
            width="1440"
            height="940"
            alt={t('Un canal de friendzz con mensajes, a la izquierda la lista de canales')}
          />
        {/if}
      </figure>
    </section>
    <a class="more" href="#casos" onclick={down}>
      {t('Para quién es')}
      <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" focusable="false"><path d="m6 9 6 6 6-6" /></svg>
    </a>
  </div>

  <section id="casos" class="cases" aria-labelledby="casos-titulo" bind:this={section}>
    <div class="cases-head">
      <h2 id="casos-titulo">{t('Para quién es')}</h2>
      {#if !tablet.phone}<p>{t('El mismo friendzz, para grupos muy distintos. Elige uno para verlo.')}</p>{/if}
    </div>
    {#if tablet.phone}
      <!-- Sin elegir: las capturas son de computadora y aquí no se leerían. -->
      <ul class="points">
        {#each cases as c (c.id)}
          <li>
            <span class="icon"><Icon name={c.icon} size={18} /></span>
            <div>
              <h2>{c.title}</h2>
              <p>{c.text}</p>
            </div>
          </li>
        {/each}
      </ul>
    {:else}
    <div class="switcher">
      <div class="list" role="tablist" aria-orientation="vertical" aria-labelledby="casos-titulo">
        {#each cases as c, i (c.id)}
          <button
            role="tab"
            id="caso-{c.id}"
            aria-selected={chosen === i}
            aria-controls="caso-vista"
            aria-labelledby="caso-{c.id}-titulo"
            aria-describedby="caso-{c.id}-texto"
            tabindex={chosen === i ? 0 : -1}
            bind:this={tabs[i]}
            onclick={() => (chosen = i)}
            onkeydown={move}
          >
            <span class="icon"><Icon name={c.icon} size={18} /></span>
            <span class="case-copy">
              <span class="case-title" id="caso-{c.id}-titulo">{c.title}</span>
              <span class="case-text" id="caso-{c.id}-texto">{c.text}</span>
            </span>
          </button>
        {/each}
      </div>
      <div class="view" id="caso-vista" role="tabpanel" tabindex="0" aria-labelledby="caso-{cases[chosen].id}">
        <!-- Las cuatro apiladas: al cambiar no hay que esperar a que cargue. -->
        {#if near}
          {#each cases as c, i (c.id)}
            <img
              src={shots(c.id)}
              width="1440"
              height="940"
              alt={chosen === i ? c.alt : ''}
              aria-hidden={chosen !== i}
              class:on={chosen === i}
              decoding="async"
            />
          {/each}
        {/if}
      </div>
    </div>
    {/if}
  </section>
</main>

<style>
  main {
    height: 100%;
    overflow-y: auto;
    background: var(--canvas);
    display: flex;
    flex-direction: column;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-4);
    height: var(--top-h);
    flex: none;
    /* Fija arriba al bajar: «Abrir friendzz» siempre a mano. */
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--canvas);
    /* Alineado con el contenido, que no pasa de 1440 px. */
    padding: 0 max(var(--s-6), calc((100% - 1440px) / 2 + var(--s-6)));
    border-bottom: 1px solid var(--line);
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--accent);
    font-weight: var(--w-strong);
    font-size: var(--t-md);
    letter-spacing: 0.02em;
  }
  /* El icono de la app (64 px): a 24 px se ve nítido también al doble de densidad. */
  .brand img {
    width: var(--s-5);
    height: var(--s-5);
    border-radius: var(--r-xs);
  }
  nav {
    display: flex;
    align-items: center;
    gap: var(--s-1);
  }
  nav .btn {
    margin-left: var(--s-3);
  }
  /* Botón secundario, pegado al principal. */
  nav .sponsor {
    margin-left: var(--s-2);
    gap: var(--s-1);
  }
  nav a {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    padding: var(--s-1) var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-6);
    text-decoration: none;
    transition:
      color var(--fast),
      background var(--fast);
  }
  /* Solo para lectores de pantalla. */
  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  nav a:hover {
    color: var(--n-8);
    background: var(--n-2);
  }

  .hero {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(360px, 5fr) 7fr;
    align-items: center;
    gap: var(--s-7);
    width: min(1440px, 100%);
    margin: 0 auto;
    padding: var(--s-7) var(--s-6);
  }

  .copy {
    display: flex;
    flex-direction: column;
    gap: var(--s-5);
    max-width: 520px;
    animation: rise-in var(--enter-slow);
  }
  h1 {
    font-size: var(--t-3xl);
    line-height: 1.1;
    letter-spacing: -0.02em;
  }
  .lead {
    color: var(--n-6);
    font-size: var(--t-md);
  }

  .points {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .points li {
    display: flex;
    gap: var(--s-3);
  }
  .icon {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--control);
    height: var(--control);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--panel);
    color: var(--n-7);
  }
  h2 {
    font-size: var(--t-sm);
  }
  .points p {
    color: var(--n-6);
  }

  .shot {
    margin: 0;
    min-width: 0;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    overflow: hidden;
    background: var(--panel);
    animation: rise-in var(--enter-slow);
  }
  .shot img,
  .shot video {
    display: block;
    width: 100%;
    height: auto;
  }

  /* La primera pantalla ocupa la ventana entera; la señal va al pie. */
  .first {
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: calc(100% - var(--top-h));
  }
  .more {
    align-self: center;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    margin-bottom: var(--s-4);
    padding: var(--s-1) var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-xs);
    text-decoration: none;
    transition:
      color var(--fast),
      background var(--fast);
  }
  .more:hover {
    color: var(--n-8);
    background: var(--n-2);
  }
  .more svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  /* ── Casos de uso ── */
  .cases {
    flex: none;
    width: min(1440px, 100%);
    margin: 0 auto;
    padding: var(--s-7) var(--s-6);
    border-top: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: var(--s-6);
    /* Al llegar con la flecha, que no la tape la barra fija. */
    scroll-margin-top: var(--top-h);
  }
  .cases-head {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .cases-head h2 {
    font-size: var(--t-2xl);
    line-height: 1.15;
    letter-spacing: -0.015em;
  }
  .cases-head p {
    color: var(--n-6);
    font-size: var(--t-md);
  }
  .switcher {
    display: grid;
    grid-template-columns: minmax(300px, 4fr) 8fr;
    align-items: start;
    gap: var(--s-6);
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .list button {
    display: flex;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid transparent;
    border-radius: var(--r-md);
    text-align: left;
    color: var(--n-6);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .list button:hover {
    background: var(--n-1);
    color: var(--n-7);
  }
  .list button[aria-selected='true'] {
    background: var(--panel);
    border-color: var(--line-strong);
    color: var(--n-7);
  }
  .list button[aria-selected='true'] .icon {
    color: var(--n-8);
    border-color: var(--line-strong);
  }
  .case-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .case-title {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .view {
    display: grid;
    aspect-ratio: 1440 / 940;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    overflow: hidden;
    background: var(--panel);
  }
  /* Apiladas en la misma celda; solo se ve la elegida. */
  .view img {
    grid-area: 1 / 1;
    display: block;
    width: 100%;
    height: auto;
    opacity: 0;
    visibility: hidden;
    transition:
      opacity var(--enter),
      visibility 0s var(--d-base);
  }
  .view img.on {
    opacity: 1;
    visibility: visible;
    transition: opacity var(--enter);
  }

  /* A media pantalla: una columna, la captura debajo. */
  @media (max-width: 1100px) {
    .hero {
      grid-template-columns: 1fr;
      align-items: start;
      justify-items: center;
      gap: var(--s-6);
    }
    .copy {
      max-width: 640px;
    }
    h1 {
      font-size: var(--t-2xl);
    }
    .shot {
      max-width: 880px;
    }
    .switcher {
      grid-template-columns: minmax(280px, 1fr) 2fr;
      gap: var(--s-5);
    }
  }
</style>
