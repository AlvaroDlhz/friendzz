<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Las cámaras encendidas en la llamada, en recuadros sobre el chat.
  import { app } from '../lib/state.svelte';
  import { callVideo } from '../lib/video.svelte';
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

  /** Cuántas columnas dejan los recuadros más grandes. */
  const columns = $derived(Math.ceil(Math.sqrt(callVideo.peers.length)));

  function screen(canvas: HTMLCanvasElement, peer: string) {
    callVideo.attach(peer, canvas);
    return { destroy: () => callVideo.attach(peer, null) };
  }
</script>

<section class="stage" class:expanded={expanded || alone} aria-label={t('Vídeo de la llamada')}>
  <div class="tiles" style:--columns={columns}>
    {#each callVideo.peers as peer (peer)}
      <div class="cell">
        <figure
          class:speaking={app.speaking[peer]}
          style:--ratio={callVideo.ratios[peer] ?? 16 / 9}
        >
          <canvas use:screen={peer}></canvas>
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
    {/each}
  </div>
  {#if !alone}
  <button
    class="size"
    onclick={() => (expanded = !expanded)}
    title={expanded ? t('Reducir el vídeo') : t('Ampliar el vídeo')}
    aria-label={expanded ? t('Reducir el vídeo') : t('Ampliar el vídeo')}
    aria-pressed={expanded}
  >
    <Icon name={expanded ? 'minimize' : 'maximize'} size={16} />
  </button>
  {/if}
</section>

<style>
  .stage {
    position: relative;
    flex: none;
    height: 42%;
    min-height: 180px;
    padding: var(--s-2);
    background: var(--n-0);
    border-bottom: 1px solid var(--n-3);
  }
  .stage.expanded {
    flex: 1;
    height: auto;
    border-bottom: none;
  }
  .tiles {
    height: 100%;
    display: grid;
    grid-template-columns: repeat(var(--columns), minmax(0, 1fr));
    grid-auto-rows: minmax(0, 1fr);
    gap: var(--s-2);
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
    background: #0d1012;
    outline: 2px solid transparent;
    outline-offset: -2px;
    transition: outline-color var(--fast);
  }
  figure.speaking {
    outline-color: var(--accent);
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
    color: #c9d1d6;
  }
  figcaption {
    position: absolute;
    left: var(--s-3);
    bottom: var(--s-3);
    max-width: calc(100% - var(--s-6) - 40px);
    padding: 2px var(--s-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border-radius: var(--r-sm);
    background: rgb(13 16 18 / 0.72);
    color: #f2f5f6;
    font-size: var(--t-xs);
    font-weight: 500;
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
    background: rgb(13 16 18 / 0.72);
    color: var(--danger);
  }
  .size {
    position: absolute;
    top: var(--s-3);
    right: var(--s-3);
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    background: rgb(13 16 18 / 0.72);
    color: #f2f5f6;
    opacity: 0;
    transition: opacity var(--fast);
  }
  .stage:hover .size,
  .size:focus-visible {
    opacity: 1;
  }
</style>
