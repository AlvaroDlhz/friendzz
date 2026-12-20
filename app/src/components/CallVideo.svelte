<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Las cámaras encendidas y las pantallas compartidas en la llamada, en
  // recuadros sobre el chat. Si alguien comparte su pantalla, esa va en
  // grande y lo demás, en una tira al lado.
  import { app, message as errorText } from '../lib/state.svelte';
  import { callVideo, screenKey } from '../lib/video.svelte';
  import Icon from './Icon.svelte';

  let {
    expanded = $bindable(false),
    alone = false,
  }: {
    expanded?: boolean;
    /** No hay chat debajo: el vídeo ocupa todo y no se puede reducir. */
    alone?: boolean;
  } = $props();

  const names = $derived(
    new Map([...app.contacts, ...app.members].map((p) => [p.id, p.name] as const)),
  );
  /** Nombres ya vistos: siguen valiendo al mirar otro servidor. */
  const known = new Map<string, string>();

  function nameOf(id: string): string {
    if (id === app.me?.id) return t('Tú');
    const name = names.get(id);
    if (name) known.set(id, name);
    return name ?? known.get(id) ?? id.slice(0, 8);
  }

  /** Quién tiene el micrófono apagado o no oye, para marcarlo en su recuadro. */
  const states = $derived(new Map(app.voice.participants.map((p) => [p.id, p])));

  /** Una pantalla compartida. La mía no se pinta: solo se avisa de que va. */
  interface Shared {
    key: string;
    peer: string;
    own: boolean;
  }
  const shared = $derived<Shared[]>([
    ...callVideo.screens.map((peer) => ({ key: screenKey(peer), peer, own: false })),
    ...(app.voice.current?.screen ? [{ key: 'own', peer: app.me?.id ?? '', own: true }] : []),
  ]);
  /** La que se eligió ver en grande; si ya no está, vale la primera. */
  let chosen = $state<string | null>(null);
  const focus = $derived(shared.find((s) => s.key === chosen) ?? shared[0] ?? null);
  const rest = $derived(shared.filter((s) => s.key !== focus?.key));

  /** Cuántas columnas dejan los recuadros más grandes. */
  const columns = $derived(Math.ceil(Math.sqrt(callVideo.peers.length)));

  function paint(canvas: HTMLCanvasElement, key: string) {
    callVideo.attach(key, canvas);
    return { destroy: () => callVideo.attach(key, null) };
  }

  const stop = () => app.setScreen(false).catch((e) => app.notify(errorText(e), 'error'));

  // Pantalla completa de verdad, donde el sistema la da.
  let stage = $state<HTMLElement>();
  let full = $state(false);
  const canFull = typeof document !== 'undefined' && document.fullscreenEnabled;
  function toggleFull() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void stage?.requestFullscreen().catch(() => {});
  }
</script>

<svelte:document onfullscreenchange={() => (full = document.fullscreenElement === stage)} />

{#snippet camera(peer: string)}
  <div class="cell">
    <figure class:speaking={app.speaking[peer]} style:--ratio={callVideo.ratios[peer] ?? 16 / 9}>
      <canvas use:paint={peer}></canvas>
      {#if callVideo.problems[peer]}
        <p class="problem">{callVideo.problems[peer]}</p>
      {/if}
      {#if states.get(peer)?.deafened}
        <span class="off" role="img" title={t('No oye')} aria-label={t('No oye')}>
          <Icon name="headphonesOff" size={16} />
        </span>
      {:else if states.get(peer)?.muted}
        <span class="off" role="img" title={t('Micrófono silenciado')} aria-label={t('Micrófono silenciado')}>
          <Icon name="micOff" size={16} />
        </span>
      {/if}
      <figcaption>{nameOf(peer)}</figcaption>
    </figure>
  </div>
{/snippet}

{#snippet screen(item: Shared, main: boolean)}
  <div class="cell">
    {#if item.own}
      <figure class="own" style:--ratio={16 / 9}>
        <div class="sharing">
          <Icon name="screenShare" size={main ? 32 : 20} />
          <p>{t('Estás compartiendo tu pantalla')}</p>
          <button class="btn" onclick={stop}>{t('Dejar de compartir')}</button>
        </div>
      </figure>
    {:else}
      <figure style:--ratio={callVideo.ratios[item.key] ?? 16 / 9}>
        <canvas use:paint={item.key}></canvas>
        {#if callVideo.problems[item.key]}
          <p class="problem">{callVideo.problems[item.key]}</p>
        {/if}
        {#if !main}
          <button
            class="pick"
            onclick={() => (chosen = item.key)}
            aria-label={t('Ver en grande la pantalla de {name}', { name: nameOf(item.peer) })}
            title={t('Ver en grande la pantalla de {name}', { name: nameOf(item.peer) })}
          ></button>
        {/if}
        <figcaption>{t('Pantalla de {name}', { name: nameOf(item.peer) })}</figcaption>
      </figure>
    {/if}
  </div>
{/snippet}

<section
  class="stage"
  class:expanded={expanded || alone}
  bind:this={stage}
  aria-label={t('Vídeo de la llamada')}
>
  {#if focus}
    <div class="focused" class:solo={rest.length + callVideo.peers.length === 0}>
      <div class="main">
        {#key focus.key}
          {@render screen(focus, true)}
        {/key}
      </div>
      {#if rest.length + callVideo.peers.length > 0}
        <div class="strip">
          {#each rest as item (item.key)}
            {@render screen(item, false)}
          {/each}
          {#each callVideo.peers as peer (peer)}
            {@render camera(peer)}
          {/each}
        </div>
      {/if}
    </div>
  {:else}
    <div class="tiles" style:--columns={columns}>
      {#each callVideo.peers as peer (peer)}
        {@render camera(peer)}
      {/each}
    </div>
  {/if}
  <div class="corner">
    {#if canFull && focus && !focus.own}
      <button
        onclick={toggleFull}
        title={full ? t('Salir de pantalla completa') : t('Pantalla completa')}
        aria-label={full ? t('Salir de pantalla completa') : t('Pantalla completa')}
        aria-pressed={full}
      >
        <Icon name={full ? 'minimize' : 'fullscreen'} size={16} />
      </button>
    {/if}
    {#if !alone && !full}
      <button
        onclick={() => (expanded = !expanded)}
        title={expanded ? t('Reducir el vídeo') : t('Ampliar el vídeo')}
        aria-label={expanded ? t('Reducir el vídeo') : t('Ampliar el vídeo')}
        aria-pressed={expanded}
      >
        <Icon name={expanded ? 'minimize' : 'maximize'} size={16} />
      </button>
    {/if}
  </div>
</section>

<style>
  .stage {
    position: relative;
    flex: none;
    height: 42%;
    min-height: 180px;
    padding: var(--s-2);
    background: var(--n-0);
    border-bottom: 1px solid var(--line);
    container: stage / size;
  }
  .stage.expanded {
    flex: 1;
    height: auto;
    border-bottom: none;
  }
  .stage:fullscreen {
    height: 100%;
    border-bottom: none;
  }
  .tiles {
    height: 100%;
    display: grid;
    grid-template-columns: repeat(var(--columns), minmax(0, 1fr));
    grid-auto-rows: minmax(0, 1fr);
    gap: var(--s-2);
  }
  /* Una pantalla en grande y, al lado, lo demás en pequeño. */
  .focused {
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 184px;
    grid-template-rows: minmax(0, 1fr);
    gap: var(--s-2);
  }
  .focused.solo {
    grid-template-columns: minmax(0, 1fr);
  }
  .main {
    min-width: 0;
    min-height: 0;
    display: grid;
  }
  .strip {
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    overflow-y: auto;
  }
  .strip .cell {
    flex: none;
    aspect-ratio: 16 / 9;
  }
  /* Con poco ancho, la tira pasa debajo. */
  @container stage (max-width: 560px) {
    .focused:not(.solo) {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: minmax(0, 1fr) 84px;
    }
    .strip {
      flex-direction: row;
      overflow: auto hidden;
    }
    .strip .cell {
      height: 100%;
    }
  }
  /* El hueco que le toca a cada persona; el recuadro toma dentro la forma
     de su imagen, así las esquinas y el nombre quedan sobre el vídeo. */
  .cell {
    min-width: 0;
    min-height: 0;
    display: grid;
    place-items: center;
    container-type: size;
  }
  figure {
    position: relative;
    margin: 0;
    width: min(100cqw, 100cqh * var(--ratio));
    aspect-ratio: var(--ratio);
    display: grid;
    place-items: center;
    overflow: hidden;
    border-radius: var(--r-lg);
    background: var(--panel);
    outline: 2px solid transparent;
    outline-offset: -2px;
    transition: outline-color var(--fast);
  }
  .strip figure {
    border-radius: var(--r-md);
  }
  figure.speaking {
    outline-color: var(--accent);
  }
  figure.own {
    background: var(--n-2);
  }
  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .problem {
    grid-area: 1 / 1;
    max-width: 260px;
    margin: 0;
    padding: var(--s-3);
    text-align: center;
    font-size: var(--t-sm);
    color: var(--n-8);
  }
  .sharing {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3);
    text-align: center;
    color: var(--n-7);
  }
  .sharing :global(svg) {
    color: var(--n-6);
  }
  .sharing p {
    margin: 0;
    font-weight: var(--w-strong);
  }
  .sharing .btn {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .sharing .btn:hover {
    background: var(--danger);
    color: var(--on-danger);
  }
  /* En la tira no cabe todo: se queda el botón, que es lo que importa. */
  .strip .sharing {
    gap: var(--s-1);
    padding: var(--s-1);
  }
  .strip .sharing p {
    display: none;
  }
  .strip .sharing .btn {
    padding: var(--s-1) var(--s-2);
    font-size: var(--t-xs);
  }
  /* Toda la miniatura es el botón que la lleva al recuadro grande. */
  .pick {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    cursor: pointer;
  }
  .pick:hover,
  .pick:focus-visible {
    box-shadow: inset 0 0 0 2px var(--n-7);
  }
  figcaption {
    pointer-events: none;
    position: absolute;
    left: var(--s-3);
    bottom: var(--s-3);
    max-width: calc(100% - var(--s-6) - 40px);
    padding: 2px var(--s-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border-radius: var(--r-sm);
    background: var(--veil);
    color: var(--n-8);
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
  }
  .strip figcaption {
    left: var(--s-2);
    bottom: var(--s-2);
    max-width: calc(100% - var(--s-4));
  }
  .off {
    position: absolute;
    right: var(--s-3);
    bottom: var(--s-3);
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    background: var(--veil);
    color: var(--danger);
  }
  .strip .off {
    right: var(--s-2);
    bottom: var(--s-2);
    width: 22px;
    height: 22px;
  }
  .corner {
    position: absolute;
    top: var(--s-3);
    right: var(--s-3);
    display: flex;
    gap: var(--s-1);
    opacity: 0;
    transition: opacity var(--fast);
  }
  .corner button {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    background: var(--veil);
    color: var(--n-8);
    transition: background var(--fast);
  }
  .corner button:hover {
    background: var(--n-4);
  }
  .stage:hover .corner,
  .corner:focus-within {
    opacity: 1;
  }
</style>
