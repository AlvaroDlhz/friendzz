<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Recorte cuadrado: la imagen se arrastra y se amplía dentro del marco, y
  // se guarda reducida a 256 px.

  let {
    src,
    busy = false,
    oncancel,
    onconfirm,
    onerror,
  }: {
    src: string;
    busy?: boolean;
    oncancel: () => void;
    /** Recibe el recorte como JPEG en base64. */
    onconfirm: (data: string) => void;
    onerror: () => void;
  } = $props();

  const FRAME = 224;
  const OUTPUT = 256;
  const MAX_ZOOM = 4;
  const MAX_BYTES = 120 * 1024;

  let img = $state<HTMLImageElement>();
  let natural = $state<{ w: number; h: number } | null>(null);
  let zoom = $state(1);
  /** Posición de la esquina de la imagen respecto al marco. */
  let x = $state(0);
  let y = $state(0);
  let drag: { px: number; py: number; x: number; y: number } | null = null;

  /** Escala con la que la imagen cubre el marco justo. */
  const base = $derived(natural ? FRAME / Math.min(natural.w, natural.h) : 1);
  const scale = $derived(base * zoom);

  function clamp() {
    if (!natural) return;
    x = Math.min(0, Math.max(FRAME - natural.w * scale, x));
    y = Math.min(0, Math.max(FRAME - natural.h * scale, y));
  }

  function loaded() {
    if (!img || !img.naturalWidth) return onerror();
    natural = { w: img.naturalWidth, h: img.naturalHeight };
    zoom = 1;
    x = (FRAME - natural.w * base) / 2;
    y = (FRAME - natural.h * base) / 2;
  }

  /** Cambia el zoom manteniendo fijo el punto del centro del marco. */
  function setZoom(next: number) {
    next = Math.min(MAX_ZOOM, Math.max(1, next));
    const cx = (FRAME / 2 - x) / scale;
    const cy = (FRAME / 2 - y) / scale;
    zoom = next;
    x = FRAME / 2 - cx * base * next;
    y = FRAME / 2 - cy * base * next;
    clamp();
  }

  function down(e: PointerEvent) {
    if (!natural) return;
    drag = { px: e.clientX, py: e.clientY, x, y };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    x = drag.x + e.clientX - drag.px;
    y = drag.y + e.clientY - drag.py;
    clamp();
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    setZoom(zoom * (e.deltaY < 0 ? 1.1 : 1 / 1.1));
  }
  function key(e: KeyboardEvent) {
    const step = e.shiftKey ? 24 : 8;
    if (e.key === 'ArrowLeft') x += step;
    else if (e.key === 'ArrowRight') x -= step;
    else if (e.key === 'ArrowUp') y += step;
    else if (e.key === 'ArrowDown') y -= step;
    else if (e.key === '+' || e.key === '=') return setZoom(zoom * 1.1);
    else if (e.key === '-') return setZoom(zoom / 1.1);
    else return;
    e.preventDefault();
    clamp();
  }

  function confirm() {
    if (!img || !natural) return;
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = OUTPUT;
    const ctx = canvas.getContext('2d');
    if (!ctx) return onerror();
    // Fondo para las imágenes con transparencia, que el JPEG no conserva.
    ctx.fillStyle = '#1c1f22';
    ctx.fillRect(0, 0, OUTPUT, OUTPUT);
    ctx.imageSmoothingQuality = 'high';
    const side = FRAME / scale;
    ctx.drawImage(img, -x / scale, -y / scale, side, side, 0, 0, OUTPUT, OUTPUT);
    for (const quality of [0.86, 0.72, 0.55]) {
      const data = canvas.toDataURL('image/jpeg', quality).split(',')[1] ?? '';
      // Tres bytes por cada cuatro caracteres de base64.
      if (data && data.length * 0.75 <= MAX_BYTES) return onconfirm(data);
    }
    onerror();
  }
</script>

<div class="cropper">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="frame"
    class:ready={natural}
    style:width="{FRAME}px"
    style:height="{FRAME}px"
    role="application"
    aria-label={t(
      'Recorte de la imagen. Arrastra o usa las flechas para moverla y + o - para ampliarla.',
    )}
    tabindex="0"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={() => (drag = null)}
    onpointercancel={() => (drag = null)}
    onwheel={wheel}
    onkeydown={key}
  >
    <img
      bind:this={img}
      {src}
      alt=""
      draggable="false"
      onload={loaded}
      onerror={onerror}
      style:width={natural ? `${natural.w * scale}px` : undefined}
      style:height={natural ? `${natural.h * scale}px` : undefined}
      style:transform="translate({x}px, {y}px)"
    />
    {#if !natural}<span class="spinner"></span>{/if}
  </div>

  <label class="zoom">
    <span class="hint">{t('Zoom')}</span>
    <input
      type="range"
      min="1"
      max={MAX_ZOOM}
      step="0.01"
      value={zoom}
      oninput={(e) => setZoom(Number(e.currentTarget.value))}
      disabled={!natural}
    />
  </label>
  <p class="hint">{t('Arrastra la imagen para encuadrarla.')}</p>

  <div class="buttons">
    <button class="btn quiet" type="button" onclick={oncancel} disabled={busy}>{t('Cancelar')}</button>
    <button class="btn primary" type="button" onclick={confirm} disabled={!natural || busy}>
      {#if busy}<span class="spinner"></span>{/if}
      {t('Usar esta imagen')}
    </button>
  </div>
</div>

<style>
  .cropper {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-3);
  }
  .frame {
    position: relative;
    overflow: hidden;
    display: grid;
    place-items: center;
    /* La misma proporción de esquinas que los avatares. */
    border-radius: 28%;
    background: var(--n-0);
    box-shadow: 0 0 0 1px var(--n-4);
    cursor: grab;
    touch-action: none;
    user-select: none;
  }
  .frame:active {
    cursor: grabbing;
  }
  .frame:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
  img {
    position: absolute;
    top: 0;
    left: 0;
    max-width: none;
    transform-origin: 0 0;
    opacity: 0;
    pointer-events: none;
  }
  .frame.ready img {
    opacity: 1;
  }
  .zoom {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    width: 224px;
  }
  .zoom input {
    flex: 1;
    min-width: 0;
    accent-color: var(--accent);
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
    width: 100%;
    margin-top: var(--s-1);
  }
</style>
