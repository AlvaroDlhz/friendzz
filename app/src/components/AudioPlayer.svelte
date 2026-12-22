<script lang="ts">
  import { i18n, t } from '../lib/i18n.svelte';
  // Un audio dentro de un mensaje. Se abre al pulsar reproducir, no antes; si
  // aún no está en este equipo, primero se descarga.
  import { onDestroy, onMount, untrack, type Snippet } from 'svelte';
  import type { FileInfo } from '../lib/api';
  import { nextSpeed, Player, speed } from '../lib/audioPlayer.svelte';
  import { formatSize, isVoice } from '../lib/files.svelte';
  import { formatClock } from '../lib/format';
  import { app, message as errorText } from '../lib/state.svelte';
  import { voiceNote } from '../lib/voiceNote.svelte';
  import { BARS, knownWave, waveOf } from '../lib/waveform';
  import Icon from './Icon.svelte';

  let {
    file,
    ready,
    downloading,
    failed,
    status,
    saving,
    onfetch,
    onsave,
    onbroken,
    stamp,
  }: {
    file: FileInfo;
    ready: boolean;
    downloading: boolean;
    failed: boolean;
    /** Cómo va la descarga, si hay algo que decir. */
    status: string | null;
    saving: boolean;
    onfetch: () => void;
    onsave: () => void;
    /** No se puede reproducir: que se vea como un archivo normal. */
    onbroken: () => void;
    /** La hora del mensaje, al final de la última fila. */
    stamp?: Snippet;
  } = $props();

  const player = new Player();
  onDestroy(() => player.close());

  // ── Forma de onda ───────────────────────────────────────────────────

  let root = $state<HTMLElement>();
  /** Ha estado a la vista: los de más arriba en el chat no se abren por si acaso. */
  let seen = $state(false);
  let gone = false;
  // Cada audio tiene su propio componente: `file` no pasa a ser otro.
  let wave = $state.raw(untrack(() => knownWave(file)));

  onMount(() => {
    const watch = new IntersectionObserver((entries) => {
      if (!entries.some((e) => e.isIntersecting)) return;
      seen = true;
      watch.disconnect();
    });
    watch.observe(root!);
    return () => {
      gone = true;
      watch.disconnect();
    };
  });

  $effect(() => {
    if (!ready || !seen || untrack(() => wave)) return;
    waveOf(file, () => !gone).then(
      (w) => {
        if (!gone) wave = w;
      },
      // Sin onda se oye igual; si falla al reproducir, ya se dirá.
      () => {},
    );
  });
  $effect(() => {
    // No es un audio: se ve como un archivo sin tener que pulsarlo.
    if (wave?.broken) untrack(onbroken);
  });

  const duration = $derived(player.duration ?? wave?.duration ?? null);
  const progress = $derived(duration ? Math.min(1, player.time / duration) : 0);

  /** Se pidió oírlo y aún se está descargando. */
  let wanted = $state(false);
  const busy = $derived(player.loading || downloading);
  const rate = $derived(`${speed.value.toLocaleString(i18n.locale)}x`);

  function play() {
    player.play(file).catch((e) => app.notify(errorText(e), 'error'));
  }

  function toggle() {
    if (busy) return;
    if (player.playing) player.pause();
    else if (ready) play();
    else {
      wanted = true;
      onfetch();
    }
  }

  $effect(() => {
    if (!wanted || !(ready || failed)) return;
    untrack(() => {
      wanted = false;
      // Si mientras tanto se ha puesto a grabar, no se cuela en su audio.
      if (ready && voiceNote.phase === 'idle') play();
    });
  });

  $effect(() => {
    if (!player.broken) return;
    untrack(() => {
      app.notify(
        t('No se pudo abrir: {reason}', {
          reason: t('este equipo no puede reproducir ese formato. Guárdalo para verlo con otro programa.'),
        }),
        'error',
      );
      onbroken();
    });
  });

  const voice = $derived(isVoice(file));
  const name = $derived(voice ? t('Mensaje de audio') : file.name);
  const label = $derived(
    player.playing
      ? t('Pausar {name}', { name })
      : downloading
        ? t('Descargando {name}', { name })
        : t('Reproducir {name}', { name }),
  );
</script>

<div class="audio" role="group" aria-label={name} bind:this={root}>
  {#if !voice}<span class="name" title={file.name}>{file.name}</span>{/if}
  <!-- Sin `disabled`: quien lo pulsa con el teclado perdería el foco al cargar. -->
  <button class="play" onclick={toggle} aria-disabled={busy} title={label} aria-label={label}>
    {#if busy}
      <span class="spinner"></span>
    {:else}
      <Icon name={player.playing ? 'pause' : 'play'} />
    {/if}
  </button>
  <div class="wave">
    <!-- Hasta tener la onda, todas al mínimo: una línea del mismo alto. -->
    {#each { length: BARS }, i}
      <span
        class="bar"
        class:past={progress > 0 && i / BARS < progress}
        style:--v={wave?.bars?.[i] ?? 0}
      ></span>
    {/each}
    <!-- Encima e invisible: con él se pulsa, se arrastra y se usa el teclado. -->
    <input
      type="range"
      min="0"
      max={duration ?? 1}
      step="any"
      value={duration ? player.time : 0}
      disabled={!duration}
      oninput={(e) => player.seek(e.currentTarget.valueAsNumber)}
      onkeydown={(e) => {
        // Con «any» el navegador daría pasos minúsculos o enormes.
        const step = { ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5 }[e.key];
        if (!step || !duration) return;
        e.preventDefault();
        player.seek(Math.min(duration, Math.max(0, player.time + step)));
      }}
      aria-label={t('Avanzar o retroceder')}
      aria-valuetext={duration
        ? t('{n} de {total}', { n: formatClock(player.time), total: formatClock(duration) })
        : undefined}
    />
  </div>
  <div class="sub">
    {#if status}
      <span class="status">{status}</span>
    {:else}
      <span class="time">
        {#if duration}
          {player.playing || player.time > 0 ? `${formatClock(player.time)} / ` : ''}{formatClock(duration)}
        {:else if player.playing || player.time > 0}
          {formatClock(player.time)}
        {:else}
          {formatSize(file.size)}
        {/if}
      </span>
      <button
        class="chip save"
        onclick={ready ? onsave : onfetch}
        disabled={saving}
        title={ready ? t('Guardar {name}', { name }) : t('Descargar {name}', { name })}
        aria-label={ready ? t('Guardar {name}', { name }) : t('Descargar {name}', { name })}
      >
        <Icon name="download" size={14} />
      </button>
      <button
        class="chip"
        onclick={nextSpeed}
        title={t('Velocidad: {rate}', { rate })}
        aria-label={t('Velocidad: {rate}', { rate })}
      >
        {rate}
      </button>
    {/if}
    {@render stamp?.()}
  </div>
</div>

<style>
  /* Sin caja propia: el globo del mensaje es la suya. */
  .audio {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: center;
    column-gap: var(--s-3);
    width: 100%;
    padding: var(--s-2) var(--s-3) 0;
  }
  .play {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: var(--primary);
    color: var(--on-primary);
    transition: background var(--fast);
  }
  .play:hover:not([aria-disabled='true']) {
    background: var(--primary-hover);
  }
  .wave {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 28px;
    border-radius: var(--r-xs);
  }
  .wave:has(input:focus-visible) {
    outline: 2px solid var(--n-7);
    outline-offset: 2px;
  }
  .bar {
    flex: none;
    width: 3px;
    height: calc(3px + var(--v) * 25px);
    border-radius: var(--r-full);
    background: var(--n-5);
    transition:
      height var(--enter),
      background var(--fast);
  }
  .wave:has(input:hover:not(:disabled)) .bar {
    background: var(--n-6);
  }
  .bar.past,
  .wave:has(input:hover:not(:disabled)) .bar.past {
    background: var(--n-8);
  }
  input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }
  input:disabled {
    cursor: default;
  }
  .sub {
    grid-column: 2;
    display: flex;
    align-items: center;
    min-height: 20px;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .status {
    flex: 1;
  }
  .time {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .chip {
    flex: none;
    display: grid;
    place-items: center;
    min-width: 28px;
    height: 20px;
    padding: 0 var(--s-1);
    border-radius: var(--r-xs);
    color: inherit;
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
    font-variant-numeric: tabular-nums;
    transition:
      background var(--fast),
      color var(--fast),
      opacity var(--fast);
  }
  .chip:hover:not(:disabled) {
    background: var(--quote-hover);
    color: var(--n-8);
  }
  /* Transparente y no escondida: con el teclado también se llega a ella. */
  .save {
    opacity: 0;
  }
  .audio:hover .save,
  .audio:focus-within .save {
    opacity: 1;
  }
  .audio .save:disabled {
    opacity: 0.5;
  }
  .name {
    grid-column: 1 / -1;
    color: var(--n-8);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
