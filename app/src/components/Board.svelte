<script lang="ts" module>
  import type { Item as Copied } from '../lib/board';

  // El lienzo no entiende variables de CSS: se leen una vez de `app.css`.
  const css = getComputedStyle(document.documentElement);
  const INK = css.getPropertyValue('--primary').trim();
  const KNOB = css.getPropertyValue('--n-2').trim();
  const SHADE = css.getPropertyValue('--n-0').trim();
  const HAZE = css.getPropertyValue('--line').trim();

  /** Dónde se dejó la vista de cada tablero, para volver al mismo sitio. */
  const cameras = new Map<string, { x: number; y: number; zoom: number }>();
  /**
   * Lo último que se copió en un tablero. `token` es lo que se deja en el
   * portapapeles del sistema: si al pegar sigue ahí, es que toca pegar esto.
   */
  let clip: { token: string; items: Copied[] } | null = null;
</script>

<script lang="ts">
  import { spell } from '../lib/spell.svelte';
  import { t } from '../lib/i18n.svelte';
  // Tablero infinito del chat abierto. Lo dibujado se guarda en el registro
  // del chat, como los mensajes; los cursores y lo que alguien tiene a medio
  // dibujar viajan aparte y no se guardan.
  import { onMount, tick, untrack } from 'svelte';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { call, inTauri, type BoardEntry } from '../lib/api';
  import { fromDroppedPath } from '../lib/files.svelte';
  import {
    COLORS,
    FONTS,
    LINE_HEIGHT,
    STROKES,
    bounds,
    draw,
    erase,
    frameOf,
    hit,
    intersects,
    measureText,
    newId,
    onPictureReady,
    outer,
    parse,
    penBox,
    scaled,
    serialize,
    spin,
    toPicture,
    turned,
    type Box,
    type Frame,
    type Item,
    type Shape,
    type Tool,
  } from '../lib/board';
  import { avatarColor } from '../lib/format';
  import { app, message as errorText, type BoardEvent } from '../lib/state.svelte';
  import { BoardTouch } from '../lib/boardTouch';
  import { drags, tablet } from '../lib/tablet.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';

  const TOOLS: { id: Tool; icon: string; label: () => string; key: string }[] = [
    { id: 'select', icon: 'cursor', label: () => t('Seleccionar'), key: 'V' },
    { id: 'hand', icon: 'hand', label: () => t('Mover la vista'), key: 'H' },
    { id: 'pen', icon: 'pencil', label: () => t('Lápiz'), key: 'P' },
    { id: 'rect', icon: 'square', label: () => t('Rectángulo'), key: 'R' },
    { id: 'ellipse', icon: 'circle', label: () => t('Elipse'), key: 'O' },
    { id: 'line', icon: 'line', label: () => t('Línea'), key: 'L' },
    { id: 'arrow', icon: 'arrow', label: () => t('Flecha'), key: 'A' },
    { id: 'text', icon: 'type', label: () => t('Texto'), key: 'T' },
    { id: 'eraser', icon: 'eraser', label: () => t('Goma de borrar'), key: 'E' },
  ];
  /** Radio del borrador en pantalla, para cada tamaño. */
  const ERASERS = [6, 12, 24];
  /** Cada cuánto se envía lo que el borrador lleva cortado, como mucho. */
  const ERASE_MS = 150;
  const SIZE_NAMES = [() => t('Fino'), () => t('Medio'), () => t('Grueso')];
  const MIN_ZOOM = 0.1;
  const MAX_ZOOM = 8;
  /** Cada cuánto se avisa a los demás de dónde estoy, como mucho. */
  const LIVE_MS = 40;
  const HEARTBEAT_MS = 2500;
  /** Sin noticias de alguien durante este tiempo, se da por ido. */
  const PEER_TTL_MS = 7000;
  /** Lo que pesa, como mucho, cada envío de elementos al chat. */
  const BATCH_BYTES = 150_000;

  const target = app.target!;
  const key = app.chatKey!;

  // ── La barra de herramientas ─────────────────────────────────────────

  /** La orilla del tablero a la que está pegada la barra. */
  type Edge = 'top' | 'bottom' | 'left' | 'right';
  const EDGES: Edge[] = ['top', 'bottom', 'left', 'right'];
  const BAR_KEY = 'friendzz.tablero.barra';

  function savedEdge(): Edge {
    // En teléfono ocupa todo el ancho de abajo: no hay otra orilla donde quepa.
    if (tablet.phone) return 'bottom';
    try {
      const saved = localStorage.getItem(BAR_KEY) as Edge | null;
      if (saved && EDGES.includes(saved)) return saved;
    } catch {
      // Sin ajustes guardados, arriba.
    }
    // En tableta, abajo: es donde llegan los pulgares.
    return tablet.on ? 'bottom' : 'top';
  }

  let edge = $state<Edge>(savedEdge());
  let bar = $state<HTMLElement>();
  /** Mientras se arrastra: dónde va la barra y en qué orilla caería. */
  let barDrag = $state<{ x: number; y: number; target: Edge } | null>(null);
  let barGrab = { x: 0, y: 0 };

  function moveBar(to: Edge) {
    edge = to;
    try {
      localStorage.setItem(BAR_KEY, to);
    } catch {
      // Sin dónde guardarlo, vale hasta cerrar.
    }
  }

  function onGripDown(e: PointerEvent) {
    // La palma, mientras se dibuja con lápiz, no se lleva la barra.
    if (tablet.on && e.pointerType === 'touch' && touch.palm) return;
    if (e.button !== 0 || !bar || !host) return;
    e.preventDefault();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const box = bar.getBoundingClientRect();
    const area = host.getBoundingClientRect();
    barGrab = { x: e.clientX - box.left, y: e.clientY - box.top };
    barDrag = { x: box.left - area.left, y: box.top - area.top, target: edge };
  }

  function onGripMove(e: PointerEvent) {
    if (!barDrag || !bar || !host) return;
    const area = host.getBoundingClientRect();
    const px = Math.min(Math.max(e.clientX - area.left, 0), area.width);
    const py = Math.min(Math.max(e.clientY - area.top, 0), area.height);
    // Cae en la orilla que el puntero tenga más cerca.
    const near: [Edge, number][] = [
      ['top', py],
      ['bottom', area.height - py],
      ['left', px],
      ['right', area.width - px],
    ];
    near.sort((a, b) => a[1] - b[1]);
    barDrag = {
      x: Math.min(Math.max(e.clientX - area.left - barGrab.x, 0), area.width - bar.offsetWidth),
      y: Math.min(Math.max(e.clientY - area.top - barGrab.y, 0), area.height - bar.offsetHeight),
      target: near[0][0],
    };
  }

  function onGripUp() {
    if (!barDrag) return;
    moveBar(barDrag.target);
    barDrag = null;
  }

  /** Con el teclado, cada flecha la lleva a su orilla. */
  function onGripKey(e: KeyboardEvent) {
    const to = ({ ArrowUp: 'top', ArrowDown: 'bottom', ArrowLeft: 'left', ArrowRight: 'right' } as const)[
      e.key as 'ArrowUp'
    ];
    if (!to) return;
    e.preventDefault();
    e.stopPropagation();
    moveBar(to);
  }

  let canvas = $state<HTMLCanvasElement>();
  let host = $state<HTMLElement>();
  let editor = $state<HTMLTextAreaElement>();

  let tool = $state<Tool>('select');
  let color = $state(COLORS[0]);
  let sizeIndex = $state(1);
  let zoomShown = $state(100);
  let loading = $state(true);
  let selectedCount = $state(0);
  let canUndo = $state(false);
  let canRedo = $state(false);
  let others = $state<{ id: string; name: string; color: string }[]>([]);
  /** Texto que se está escribiendo, en coordenadas del tablero. */
  let editing = $state<{
    id: string | null;
    x: number;
    y: number;
    value: string;
    size: number;
    color: string;
  } | null>(null);
  let cursorStyle = $state('default');

  // Nada de lo que sigue es reactivo: el lienzo se repinta a mano.
  const items = new Map<string, Item>();
  const selected = new Set<string>();
  const camera = cameras.get(key) ?? { x: 0, y: 0, zoom: 1 };
  let placed = cameras.has(key);
  let ctx: CanvasRenderingContext2D | null = null;
  let font = 'sans-serif';
  let width = 0;
  let height = 0;
  let dirty = true;
  let frame = 0;
  let spaceHeld = false;

  type Change = { before: Map<string, Item | null>; after: Map<string, Item | null> };
  const undoStack: Change[] = [];
  const redoStack: Change[] = [];

  /** Un tirador del recuadro de selección. `hx`,`hy` dicen de qué lado tira. */
  type Handle =
    | { kind: 'scale'; hx: number; hy: number }
    | { kind: 'rotate' }
    | { kind: 'end'; which: 0 | 1 };
  type Gesture =
    | { kind: 'pan'; sx: number; sy: number; cx: number; cy: number }
    | { kind: 'draw'; item: Item; ox: number; oy: number; points: number[] }
    | { kind: 'move'; ox: number; oy: number; originals: Item[]; moved: boolean }
    | {
        kind: 'scale';
        hx: number;
        hy: number;
        frame: Frame;
        /** Lo que separa el puntero del tirador al agarrarlo. */
        grab: { x: number; y: number };
        /** Lo seleccionado solo se puede estirar por igual a lo ancho y a lo alto. */
        even: boolean;
        originals: Item[];
        moved: boolean;
      }
    | { kind: 'rotate'; frame: Frame; from: number; single: boolean; originals: Item[]; moved: boolean }
    | { kind: 'end'; which: 0 | 1; originals: Item[]; moved: boolean }
    | {
        kind: 'erase';
        x: number;
        y: number;
        before: Map<string, Item | null>;
        after: Map<string, Item | null>;
        /** Lo cortado que aún no se ha enviado. */
        pending: Map<string, Item | null>;
        timer: ReturnType<typeof setTimeout> | undefined;
      }
    | { kind: 'marquee'; ox: number; oy: number; box: Box; keep: Set<string> };
  let gesture: Gesture | null = null;
  // Solo en tableta, para poder dejar un gesto a medias sin pisar a nadie:
  /** Lo que ha llegado de otros desde que empezó. */
  const arrived = new Map<string, Item | null>();
  /** Lo que ya he enviado yo, tal como vuelve en los avisos. */
  const sent = new Map<string, Set<string>>();
  /** Lo que he enviado de cada elemento y aún no ha vuelto en un aviso, lo más reciente al final. */
  const mine = new Map<string, string[]>();
  /** Lo que separa el dedo de lo que lleva agarrado, para que no dé un salto. */
  let slip: { x: number; y: number } | null = null;
  /** Dónde está de verdad lo que ha agarrado. */
  let held = { x: 0, y: 0 };
  /** El tirador que hay bajo el puntero, para poner su cursor. */
  let hover: Handle | null = null;

  interface Peer {
    x: number | null;
    y: number | null;
    draft: Item | null;
    moves: Map<string, { x: number; y: number }>;
    seen: number;
  }
  const peers = new Map<string, Peer>();
  /** Mi cursor en el tablero, o `null` si está fuera. */
  let pointer: { x: number; y: number } | null = null;
  let liveTimer: ReturnType<typeof setTimeout> | undefined;
  let lastLive = 0;

  const invalidate = () => (dirty = true);

  // ── Coordenadas ─────────────────────────────────────────────────────

  const toWorld = (sx: number, sy: number) => ({
    x: (sx - camera.x) / camera.zoom,
    y: (sy - camera.y) / camera.zoom,
  });

  function local(e: { clientX: number; clientY: number }) {
    const rect = canvas!.getBoundingClientRect();
    return { sx: e.clientX - rect.left, sy: e.clientY - rect.top };
  }

  function zoomAt(sx: number, sy: number, zoom: number) {
    const next = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom));
    const at = toWorld(sx, sy);
    camera.zoom = next;
    camera.x = sx - at.x * next;
    camera.y = sy - at.y * next;
    zoomShown = Math.round(next * 100);
    placeEditor();
    invalidate();
  }

  /** Encuadra todo lo dibujado, o deja el origen en el centro si no hay nada. */
  function fit() {
    let box: Box | null = null;
    for (const item of items.values()) {
      const b = outer(item);
      if (!box) box = { ...b };
      else {
        const x2 = Math.max(box.x + box.w, b.x + b.w);
        const y2 = Math.max(box.y + box.h, b.y + b.h);
        box.x = Math.min(box.x, b.x);
        box.y = Math.min(box.y, b.y);
        box.w = x2 - box.x;
        box.h = y2 - box.y;
      }
    }
    if (!box) {
      camera.zoom = 1;
      camera.x = width / 2;
      camera.y = height / 2;
    } else {
      const margin = 80;
      const zoom = Math.min(
        1,
        (width - margin * 2) / Math.max(box.w, 1),
        (height - margin * 2) / Math.max(box.h, 1),
      );
      camera.zoom = Math.max(MIN_ZOOM, zoom);
      camera.x = width / 2 - (box.x + box.w / 2) * camera.zoom;
      camera.y = height / 2 - (box.y + box.h / 2) * camera.zoom;
    }
    zoomShown = Math.round(camera.zoom * 100);
    invalidate();
  }

  // ── Pintado ─────────────────────────────────────────────────────────

  function ordered(): Item[] {
    return [...items.values()].sort((a, b) => a.z - b.z || (a.id < b.id ? -1 : 1));
  }

  function nameOf(id: string): string {
    return (
      app.members.find((m) => m.id === id)?.name ??
      app.contacts.find((c) => c.id === id)?.name ??
      t('Alguien')
    );
  }

  function render() {
    frame = requestAnimationFrame(render);
    if (!dirty || !ctx || !canvas) return;
    dirty = false;
    const ratio = window.devicePixelRatio || 1;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, height);
    paintGrid(ctx);
    ctx.setTransform(
      ratio * camera.zoom,
      0,
      0,
      ratio * camera.zoom,
      ratio * camera.x,
      ratio * camera.y,
    );

    // Lo que otros tienen agarrado se pinta donde lo llevan.
    const carried = new Map<string, { x: number; y: number }>();
    for (const peer of peers.values()) {
      for (const [id, at] of peer.moves) carried.set(id, at);
    }
    const view: Box = {
      x: -camera.x / camera.zoom,
      y: -camera.y / camera.zoom,
      w: width / camera.zoom,
      h: height / camera.zoom,
    };
    for (const item of ordered()) {
      if (editing?.id === item.id) continue;
      const at = carried.get(item.id);
      const shown = at ? { ...item, x: at.x, y: at.y } : item;
      const box = outer(shown);
      const pad = shown.size;
      if (!intersects({ x: box.x - pad, y: box.y - pad, w: box.w + pad * 2, h: box.h + pad * 2 }, view)) {
        continue;
      }
      draw(ctx, shown, font);
    }
    for (const peer of peers.values()) {
      if (peer.draft) draw(ctx, peer.draft, font);
    }
    if (gesture?.kind === 'draw') draw(ctx, gesture.item, font);

    // Selección y recuadro de arrastre, con trazo de grosor fijo en pantalla.
    const px = 1 / camera.zoom;
    ctx.lineWidth = 1.5 * px;
    ctx.strokeStyle = INK;
    ctx.setLineDash([]);
    const many = selected.size > 1;
    for (const id of selected) {
      const item = items.get(id);
      if (!item || item.t === 'line' || item.t === 'arrow') continue;
      const f = frameOf(item);
      const pad = PAD * px;
      ctx.save();
      ctx.translate(f.cx, f.cy);
      ctx.rotate(f.r);
      if (many) ctx.globalAlpha = 0.5;
      ctx.strokeRect(-f.w / 2 - pad, -f.h / 2 - pad, f.w + pad * 2, f.h + pad * 2);
      ctx.restore();
    }
    // Los tiradores, salvo mientras se está transformando algo.
    const busy = gesture?.kind === 'scale' || gesture?.kind === 'rotate';
    if (tool === 'select' && !busy && !editing) {
      const f = selectionFrame();
      const big = tablet.on ? 1.75 * px : px;
      const knob = (x: number, y: number, round = false) => {
        ctx!.beginPath();
        if (round) ctx!.arc(x, y, 4.5 * big, 0, Math.PI * 2);
        else ctx!.rect(x - 4 * big, y - 4 * big, 8 * big, 8 * big);
        ctx!.fill();
        ctx!.stroke();
      };
      ctx.fillStyle = KNOB;
      if (f) {
        ctx.save();
        ctx.translate(f.cx, f.cy);
        ctx.rotate(f.r);
        const pad = PAD * px;
        if (many) ctx.strokeRect(-f.w / 2 - pad, -f.h / 2 - pad, f.w + pad * 2, f.h + pad * 2);
        const top = -f.h / 2 - pad;
        ctx.beginPath();
        ctx.moveTo(0, top);
        ctx.lineTo(0, top - STEM * px);
        ctx.stroke();
        knob(0, top - STEM * px, true);
        for (const h of scaleHandles()) knob(h.hx * (f.w / 2 + pad), h.hy * (f.h / 2 + pad));
        ctx.restore();
      } else {
        const line = onlyLine();
        if (line) {
          knob(line.x, line.y, true);
          knob(line.x + line.w, line.y + line.h, true);
        }
      }
    }
    if (gesture?.kind === 'marquee') {
      const box = gesture.box;
      ctx.fillStyle = HAZE;
      ctx.fillRect(box.x, box.y, box.w, box.h);
      ctx.setLineDash([4 * px, 4 * px]);
      ctx.strokeRect(box.x, box.y, box.w, box.h);
      ctx.setLineDash([]);
    }

    // El borrador: un círculo con lo que va a borrar.
    if (tool === 'eraser' && pointer && !spaceHeld && gesture?.kind !== 'pan') {
      ctx.beginPath();
      ctx.arc(pointer.x, pointer.y, eraserRadius(), 0, Math.PI * 2);
      ctx.fillStyle = HAZE;
      ctx.fill();
      ctx.strokeStyle = INK;
      ctx.lineWidth = 1.25 * px;
      ctx.stroke();
    }

    // Cursores de los demás, en tamaño de pantalla.
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    for (const [id, peer] of peers) {
      if (peer.x === null || peer.y === null) continue;
      paintCursor(
        ctx,
        peer.x * camera.zoom + camera.x,
        peer.y * camera.zoom + camera.y,
        nameOf(id),
        avatarColor(id),
      );
    }
  }

  function paintGrid(c: CanvasRenderingContext2D) {
    let step = 24 * camera.zoom;
    while (step < 16) step *= 4;
    const startX = ((camera.x % step) + step) % step;
    const startY = ((camera.y % step) + step) % step;
    c.fillStyle = HAZE;
    for (let x = startX; x < width; x += step) {
      for (let y = startY; y < height; y += step) c.fillRect(x - 0.75, y - 0.75, 1.5, 1.5);
    }
  }

  function paintCursor(c: CanvasRenderingContext2D, x: number, y: number, name: string, tint: string) {
    c.fillStyle = tint;
    c.strokeStyle = SHADE;
    c.lineWidth = 1.5;
    c.lineJoin = 'round';
    c.beginPath();
    c.moveTo(x, y);
    c.lineTo(x + 4.5, y + 15);
    c.lineTo(x + 7.5, y + 8.5);
    c.lineTo(x + 14, y + 6.5);
    c.closePath();
    c.fill();
    c.stroke();
    c.font = `600 12px ${font}`;
    c.textBaseline = 'middle';
    const label = name.length > 18 ? `${name.slice(0, 17)}…` : name;
    const w = c.measureText(label).width + 12;
    c.beginPath();
    c.roundRect(x + 12, y + 16, w, 20, 6);
    c.fill();
    c.fillStyle = SHADE;
    c.fillText(label, x + 18, y + 26.5);
  }

  // ── Cambios ─────────────────────────────────────────────────────────

  function syncFlags() {
    selectedCount = selected.size;
    canUndo = undoStack.length > 0;
    canRedo = redoStack.length > 0;
  }

  /** Los envíos van de uno en uno, para que lleguen en el orden en que se hicieron. */
  let sending: Promise<void> = Promise.resolve();

  /** Envía al chat un conjunto de cambios ya aplicados aquí: `null` es quitar. */
  function transmit(after: Map<string, Item | null>) {
    const puts = [...after.values()].filter((item) => item !== null);
    const dels = [...after].filter(([, item]) => item === null).map(([id]) => id);
    sending = sending.then(async () => {
      try {
        // En tandas, por si son muchos elementos a la vez o pesan mucho, como
        // las imágenes: cada envío tiene un tope de elementos y de tamaño.
        let batch: { id: string; data: string }[] = [];
        let weight = 0;
        const send = async () => {
          if (batch.length > 0) await call('boardPut', { ...target, items: batch });
          batch = [];
          weight = 0;
        };
        for (const item of puts) {
          const data = serialize(item);
          mine.set(item.id, [...(mine.get(item.id) ?? []).slice(-9), data]);
          if (batch.length >= 100 || weight + data.length > BATCH_BYTES) await send();
          batch.push({ id: item.id, data });
          weight += data.length;
        }
        await send();
        for (let i = 0; i < dels.length; i += 200) {
          await call('boardDel', { ...target, ids: dels.slice(i, i + 200) });
        }
      } catch (e) {
        app.notify(errorText(e), 'error');
      }
    });
  }

  /** Aplica aquí y envía al chat un conjunto de cambios: `null` es quitar. */
  function push(after: Map<string, Item | null>) {
    for (const [id, item] of after) {
      if (item) items.set(id, item);
      else {
        items.delete(id);
        selected.delete(id);
      }
    }
    syncFlags();
    invalidate();
    transmit(after);
  }

  /** Un cambio hecho por mí: se aplica y queda apuntado para poder deshacerlo. */
  function commit(after: Map<string, Item | null>) {
    const before = new Map<string, Item | null>();
    for (const id of after.keys()) before.set(id, items.get(id) ?? null);
    undoStack.push({ before, after });
    if (undoStack.length > 200) undoStack.shift();
    redoStack.length = 0;
    push(after);
  }

  function undo() {
    const change = undoStack.pop();
    if (!change) return;
    redoStack.push(change);
    selected.clear();
    push(change.before);
  }

  function redo() {
    const change = redoStack.pop();
    if (!change) return;
    undoStack.push(change);
    selected.clear();
    push(change.after);
  }

  function removeSelected() {
    if (selected.size === 0) return;
    commit(new Map([...selected].map((id) => [id, null])));
  }

  // ── Selección: recuadro, tiradores y lo que se hace con ella ─────────

  /** Lo que el recuadro de selección sobresale de lo seleccionado, en pantalla. */
  const PAD = 6;
  /** Lo que el tirador de girar se separa del recuadro, en pantalla. */
  const STEM = 22;

  function chosen(): Item[] {
    return [...selected].flatMap((id) => {
      const item = items.get(id);
      return item ? [item] : [];
    });
  }

  /** La única línea o flecha seleccionada: esas se agarran por las puntas. */
  function onlyLine(): Item | null {
    if (selected.size !== 1) return null;
    const item = chosen()[0];
    return item && (item.t === 'line' || item.t === 'arrow') ? item : null;
  }

  /** El recuadro que envuelve lo seleccionado, girado si es un solo elemento. */
  function selectionFrame(): Frame | null {
    const list = chosen();
    if (list.length === 0 || onlyLine()) return null;
    if (list.length === 1) return frameOf(list[0]);
    let x1 = Infinity;
    let y1 = Infinity;
    let x2 = -Infinity;
    let y2 = -Infinity;
    for (const item of list) {
      const box = outer(item);
      x1 = Math.min(x1, box.x);
      y1 = Math.min(y1, box.y);
      x2 = Math.max(x2, box.x + box.w);
      y2 = Math.max(y2, box.y + box.h);
    }
    return { cx: (x1 + x2) / 2, cy: (y1 + y2) / 2, w: x2 - x1, h: y2 - y1, r: 0 };
  }

  /** Solo por igual a lo ancho y a lo alto: imágenes, textos y grupos. */
  function evenOnly(): boolean {
    const list = chosen();
    return list.length !== 1 || list[0].t === 'image' || list[0].t === 'text';
  }

  function scaleHandles(): { hx: number; hy: number }[] {
    const corners = [
      { hx: -1, hy: -1 },
      { hx: 1, hy: -1 },
      { hx: 1, hy: 1 },
      { hx: -1, hy: 1 },
    ];
    if (evenOnly()) return corners;
    return [...corners, { hx: 0, hy: -1 }, { hx: 1, hy: 0 }, { hx: 0, hy: 1 }, { hx: -1, hy: 0 }];
  }

  /** Con el dedo caen varios a la vez: gana el más cercano. */
  function nearestHandle(lx: number, ly: number, f: Frame, pad: number, px: number): Handle | null {
    let near = Math.min(22, Math.max(10, Math.min(f.w, f.h) / px / 3)) * px;
    let best: Handle | null = null;
    for (const h of scaleHandles()) {
      const away = Math.hypot(lx - h.hx * (f.w / 2 + pad), ly - h.hy * (f.h / 2 + pad));
      if (away > near) continue;
      near = away;
      best = { kind: 'scale', ...h };
    }
    return best;
  }

  /** El tirador que hay en ese punto del tablero, si hay alguno. */
  function handleAt(x: number, y: number): Handle | null {
    if (tool !== 'select' || editing) return null;
    const px = 1 / camera.zoom;
    const reach = 8 * px;
    // Con el dedo se apunta peor: agarres más anchos, sin comerse lo pequeño.
    const thumb = tablet.on && touch.finger;
    const line = onlyLine();
    if (line) {
      const tip = thumb ? Math.min(22, Math.max(10, Math.hypot(line.w, line.h) / px / 3)) * px : reach;
      if (Math.hypot(x - line.x - line.w, y - line.y - line.h) <= tip) return { kind: 'end', which: 1 };
      if (Math.hypot(x - line.x, y - line.y) <= tip) return { kind: 'end', which: 0 };
      return null;
    }
    const f = selectionFrame();
    if (!f) return null;
    const at = spin(x, y, f.cx, f.cy, -f.r);
    const lx = at.x - f.cx;
    const ly = at.y - f.cy;
    const pad = PAD * px;
    if (Math.hypot(lx, ly + f.h / 2 + pad + STEM * px) <= (thumb ? 18 * px : reach)) return { kind: 'rotate' };
    if (thumb) return nearestHandle(lx, ly, f, pad, px);
    for (const h of scaleHandles()) {
      if (Math.hypot(lx - h.hx * (f.w / 2 + pad), ly - h.hy * (f.h / 2 + pad)) <= reach) {
        return { kind: 'scale', ...h };
      }
    }
    return null;
  }

  /** Las copias de lo seleccionado, tal como están ahora. */
  const copies = () => chosen().map((item) => ({ ...item }));

  /** Pone copias en el tablero: centradas en `at`, o un poco corridas. */
  function addCopies(list: Item[], at?: { x: number; y: number }) {
    if (list.length === 0) return;
    finishText();
    let dx = 16 / camera.zoom;
    let dy = dx;
    if (at) {
      let x1 = Infinity;
      let y1 = Infinity;
      let x2 = -Infinity;
      let y2 = -Infinity;
      for (const item of list) {
        const box = outer(item);
        x1 = Math.min(x1, box.x);
        y1 = Math.min(y1, box.y);
        x2 = Math.max(x2, box.x + box.w);
        y2 = Math.max(y2, box.y + box.h);
      }
      dx = at.x - (x1 + x2) / 2;
      dy = at.y - (y1 + y2) / 2;
    }
    const after = new Map<string, Item | null>();
    let z = topZ();
    for (const item of [...list].sort((a, b) => a.z - b.z)) {
      const id = newId();
      after.set(id, { ...item, id, x: item.x + dx, y: item.y + dy, z: z++ });
    }
    commit(after);
    tool = 'select';
    selected.clear();
    for (const id of after.keys()) selected.add(id);
    syncFlags();
    updateCursor();
    invalidate();
  }

  function duplicate() {
    addCopies(copies());
  }

  /** Sube lo seleccionado encima de todo, o lo baja debajo de todo. */
  function restack(front: boolean) {
    const list = chosen().sort((a, b) => a.z - b.z);
    if (list.length === 0) return;
    let z = front ? topZ() : Math.min(...[...items.values()].map((item) => item.z)) - list.length;
    commit(new Map(list.map((item) => [item.id, { ...item, z: z++ }])));
  }

  function nudge(dx: number, dy: number) {
    const list = chosen();
    if (list.length === 0) return;
    commit(new Map(list.map((item) => [item.id, { ...item, x: item.x + dx, y: item.y + dy }])));
  }

  function onCopy(e: ClipboardEvent, cut = false) {
    if (app.dialog || writing(e) || selected.size === 0) return;
    // Si hay texto marcado en otra parte, se copia eso y no lo del tablero.
    if (window.getSelection()?.toString()) return;
    clip = { token: `friendzz-tablero:${newId()}`, items: copies() };
    e.clipboardData?.setData('text/plain', clip.token);
    e.preventDefault();
    if (cut) removeSelected();
  }

  // ── Borrador ────────────────────────────────────────────────────────

  const eraserRadius = () => ERASERS[sizeIndex] / camera.zoom;

  /** Pasa el borrador desde donde estaba hasta `(x, y)`. */
  function eraseTo(g: Extract<Gesture, { kind: 'erase' }>, x: number, y: number) {
    const radius = eraserRadius();
    for (const item of [...items.values()]) {
      const left = erase(item, g.x, g.y, x, y, radius);
      if (!left) continue;
      const change = new Map<string, Item | null>(left.map((piece) => [piece.id, piece]));
      if (!change.has(item.id)) change.set(item.id, null);
      for (const [id, piece] of change) {
        if (!g.before.has(id)) g.before.set(id, items.get(id) ?? null);
        g.after.set(id, piece);
        g.pending.set(id, piece);
        if (piece) items.set(id, piece);
        else items.delete(id);
      }
    }
    g.x = x;
    g.y = y;
    if (g.pending.size > 0 && g.timer === undefined) {
      g.timer = setTimeout(() => flushErase(g), ERASE_MS);
    }
  }

  /** Envía lo que el borrador lleva cortado, para que los demás lo vean ya. */
  function flushErase(g: Extract<Gesture, { kind: 'erase' }>) {
    clearTimeout(g.timer);
    g.timer = undefined;
    if (g.pending.size === 0) return;
    if (tablet.on) {
      for (const [id, item] of g.pending) {
        if (!sent.has(id)) sent.set(id, new Set());
        sent.get(id)!.add(item ? serialize(item) : '');
      }
    }
    transmit(new Map(g.pending));
    g.pending.clear();
  }

  function topZ(): number {
    let z = 0;
    for (const item of items.values()) z = Math.max(z, item.z);
    return z + 1;
  }

  /** Cambia color o tamaño: de lo seleccionado si hay algo, y de lo próximo. */
  function restyle(change: { color?: string; sizeIndex?: number }) {
    if (change.color) color = change.color;
    if (change.sizeIndex !== undefined) sizeIndex = change.sizeIndex;
    if (editing) {
      editing.color = color;
      editing.size = FONTS[sizeIndex];
      void tick().then(placeEditor);
      return;
    }
    if (selected.size === 0) return;
    const after = new Map<string, Item | null>();
    for (const id of selected) {
      const item = items.get(id);
      if (!item) continue;
      const next = { ...item };
      if (change.color) next.color = change.color;
      if (change.sizeIndex !== undefined) {
        if (item.t === 'text') {
          next.size = FONTS[change.sizeIndex];
          Object.assign(next, measureText(ctx!, item.text ?? '', next.size, font));
        } else if (item.t !== 'image') {
          next.size = STROKES[change.sizeIndex];
        }
      }
      after.set(id, next);
    }
    if (after.size) commit(after);
  }

  /**
   * `theirs`, con la forma que le está dando el gesto: al mover solo es mía la
   * posición; al ampliar o girar, lo que eso cambia. El color, el texto y lo
   * demás son de quien los haya cambiado.
   */
  function reshaped(kind: 'move' | 'scale' | 'rotate' | 'end', own: Item, theirs: Item): Item {
    const next = { ...theirs, x: own.x, y: own.y };
    if (kind === 'move') return next;
    if (own.t === 'pen' || own.t === 'line' || own.t === 'arrow') {
      next.w = own.w;
      next.h = own.h;
      if (own.pts) next.pts = own.pts;
    } else if (kind === 'rotate') {
      next.r = own.r;
    } else if (own.t === 'text') {
      next.size = own.size;
      Object.assign(next, measureText(ctx!, next.text ?? '', next.size, font));
    } else {
      next.w = own.w;
      next.h = own.h;
    }
    return next;
  }

  /** Si es un envío mío que vuelve cuando ya he enviado otro del mismo elemento. */
  function outdated(entry: BoardEntry): boolean {
    const own = mine.get(entry.id);
    const i = own && !entry.deleted ? own.lastIndexOf(entry.data) : -1;
    if (!own || i < 0) return false;
    // Ya ha vuelto: si llega otra vez lo mismo, es que alguien lo ha dejado así.
    own.splice(0, i + 1);
    if (own.length === 0) mine.delete(entry.id);
    return own.length > 0;
  }

  /**
   * Otra persona ha cambiado algo que tengo agarrado: el gesto sigue sobre lo
   * suyo, para no pisárselo al soltar. Dice si ya está aplicado.
   */
  function regrab(entry: BoardEntry, theirs: Item | null, late: boolean): boolean {
    const g = gesture;
    if (!g || !('originals' in g)) return false;
    const i = g.originals.findIndex((o) => o.id === entry.id);
    if (i < 0) return false;
    if (!theirs) {
      // Lo han borrado: se suelta, y no vuelve a salir.
      g.originals.splice(i, 1);
      if (g.originals.length === 0) {
        gesture = null;
        updateCursor();
      }
      return false;
    }
    // Un envío mío anterior que vuelve con retraso no es un cambio de nadie.
    if (late) return true;
    if (!g.moved) {
      g.originals[i] = theirs;
      return false;
    }
    const now = items.get(entry.id) ?? g.originals[i];
    g.originals[i] = reshaped(g.kind, g.originals[i], theirs);
    items.set(entry.id, reshaped(g.kind, now, theirs));
    return true;
  }

  function onRemote(entries: BoardEntry[]) {
    for (const entry of entries) {
      const item = entry.deleted ? null : parse(entry.id, entry.data);
      if (tablet.on && gesture && !sent.get(entry.id)?.has(entry.deleted ? '' : entry.data)) {
        arrived.set(entry.id, item);
      }
      if (regrab(entry, item, outdated(entry))) continue;
      if (item) items.set(entry.id, item);
      else {
        items.delete(entry.id);
        selected.delete(entry.id);
      }
    }
    syncFlags();
    invalidate();
  }

  // ── Presencia ───────────────────────────────────────────────────────

  function refreshOthers() {
    others = [...peers.keys()].map((id) => ({ id, name: nameOf(id), color: avatarColor(id) }));
  }

  function sendLive(extra: Record<string, unknown> = {}) {
    clearTimeout(liveTimer);
    lastLive = Date.now();
    const payload: Record<string, unknown> = { ...extra };
    if (pointer) {
      payload.x = Math.round(pointer.x);
      payload.y = Math.round(pointer.y);
    }
    if (gesture?.kind === 'draw') payload.d = { id: gesture.item.id, ...JSON.parse(serialize(gesture.item)) };
    if (gesture?.kind === 'move' && gesture.moved) {
      payload.m = gesture.originals.slice(0, 150).map((o) => {
        const now = items.get(o.id) ?? o;
        return [o.id, Math.round(now.x), Math.round(now.y)];
      });
    }
    let data = JSON.stringify(payload);
    // Un trazo muy largo no cabe en un aviso: se manda sin él.
    if (data.length > 20_000) {
      delete payload.d;
      data = JSON.stringify(payload);
    }
    call('boardLive', { ...target, data }).catch(() => {});
  }

  /** Avisa de mi estado sin pasarse de frecuencia, y solo si hay alguien mirando. */
  function live() {
    if (peers.size === 0) return;
    const wait = LIVE_MS - (Date.now() - lastLive);
    if (wait <= 0) sendLive();
    else {
      clearTimeout(liveTimer);
      liveTimer = setTimeout(() => sendLive(), wait);
    }
  }

  function onLive(peerId: string, data: string) {
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(data);
    } catch {
      return;
    }
    if (msg.bye) {
      if (peers.delete(peerId)) refreshOthers();
      invalidate();
      return;
    }
    const known = peers.has(peerId);
    const peer: Peer = {
      x: typeof msg.x === 'number' ? msg.x : null,
      y: typeof msg.y === 'number' ? msg.y : null,
      draft: null,
      moves: new Map(),
      seen: Date.now(),
    };
    const d = msg.d as { id?: unknown } | undefined;
    if (d && typeof d.id === 'string') peer.draft = parse(d.id, d);
    if (Array.isArray(msg.m)) {
      for (const move of msg.m.slice(0, 150)) {
        if (Array.isArray(move) && typeof move[0] === 'string') {
          peer.moves.set(move[0], { x: Number(move[1]) || 0, y: Number(move[2]) || 0 });
        }
      }
    }
    peers.set(peerId, peer);
    if (!known) refreshOthers();
    // A quien acaba de llegar se le contesta para que me vea enseguida.
    if (msg.hi || !known) sendLive();
    invalidate();
  }

  // ── Texto ───────────────────────────────────────────────────────────

  function placeEditor() {
    if (!editor || !editing) return;
    const size = editing.size * camera.zoom;
    editor.style.left = `${editing.x * camera.zoom + camera.x}px`;
    editor.style.top = `${editing.y * camera.zoom + camera.y}px`;
    editor.style.fontSize = `${size}px`;
    editor.style.height = 'auto';
    editor.style.width = 'auto';
    editor.style.height = `${editor.scrollHeight}px`;
    const longest = Math.max(...editing.value.split('\n').map((l) => l.length), 1);
    editor.style.width = `${Math.max(size * 0.62 * (longest + 2), size * 3)}px`;
  }

  async function startText(x: number, y: number, existing?: Item) {
    finishText();
    editing = existing
      ? {
          id: existing.id,
          x: existing.x,
          y: existing.y,
          value: existing.text ?? '',
          size: existing.size,
          color: existing.color,
        }
      : { id: null, x, y: y - (FONTS[sizeIndex] * LINE_HEIGHT) / 2, value: '', size: FONTS[sizeIndex], color };
    selected.clear();
    syncFlags();
    invalidate();
    // Con letra más pequeña, Safari ampliaría la página entera al escribir.
    if (tablet.on && editing.size * camera.zoom < 16) {
      zoomAt(editing.x * camera.zoom + camera.x, editing.y * camera.zoom + camera.y, 16 / editing.size);
    }
    await tick();
    placeEditor();
    editor?.focus();
  }

  function finishText() {
    const edit = editing;
    if (!edit) return;
    editing = null;
    // Como con las figuras: tras escribir se vuelve a seleccionar.
    if (tool === 'text') tool = 'select';
    updateCursor();
    invalidate();
    const text = edit.value.replace(/\s+$/, '');
    if (!text.trim()) {
      if (edit.id && items.has(edit.id)) commit(new Map([[edit.id, null]]));
      return;
    }
    const previous = edit.id ? items.get(edit.id) : undefined;
    const item: Item = {
      id: edit.id ?? newId(),
      t: 'text',
      x: edit.x,
      y: edit.y,
      ...measureText(ctx!, text, edit.size, font),
      text: text.slice(0, 2000),
      color: edit.color,
      size: edit.size,
      z: previous?.z ?? topZ(),
    };
    if (previous?.r) item.r = previous.r;
    if (previous && previous.text === item.text && previous.size === item.size && previous.color === item.color) {
      return;
    }
    commit(new Map([[item.id, item]]));
  }

  // ── Dedo y lápiz ────────────────────────────────────────────────────

  /** El dedo también pinta. Con un lápiz a mano, solo si se pide. */
  let fingerPaints = $state(!BoardTouch.penKnown);
  let penKnown = $state(BoardTouch.penKnown);
  /** Abierto, el cuadro de color y grosor de la tableta. */
  let inks = $state(false);

  const touch = new BoardTouch({
    abandon,
    finish,
    working: () => !!gesture && gesture.kind !== 'pan' && gesture.kind !== 'marquee',
    paints: () => !['select', 'hand', 'text'].includes(tool),
    pinch: (from, to, scale) => {
      camera.x += to.x - from.x;
      camera.y += to.y - from.y;
      zoomAt(to.x, to.y, camera.zoom * scale);
    },
    onpen: () => {
      penKnown = true;
      fingerPaints = false;
      // Quien acerca un lápiz quiere dibujar.
      if (tool === 'select' || tool === 'hand') chooseTool('pen');
      app.notify(t('Ahora dibuja el lápiz y el dedo mueve la vista.'));
    },
  });

  /**
   * Deja lo que se tenía a medias como estaba antes de empezar. Solo lo mío: lo
   * que otra persona haya cambiado entretanto se queda con su cambio.
   */
  function abandon() {
    const g = gesture;
    gesture = null;
    if (!g) return;
    const back = (id: string, before: Item | null) => {
      const item = arrived.has(id) ? arrived.get(id)! : before;
      if (item === (items.get(id) ?? null)) return false;
      if (item) items.set(id, item);
      else {
        items.delete(id);
        selected.delete(id);
      }
      return true;
    };
    if ('originals' in g) {
      for (const original of g.originals) back(original.id, original);
    } else if (g.kind === 'erase') {
      clearTimeout(g.timer);
      // A los demás solo se les deshace lo que ya les había llegado.
      const undone = new Map<string, Item | null>();
      for (const [id, before] of g.before) {
        if (back(id, before) && sent.has(id)) undone.set(id, items.get(id) ?? null);
      }
      if (undone.size > 0) transmit(undone);
    }
    syncFlags();
    updateCursor();
    invalidate();
    if (peers.size) sendLive();
  }

  /** El tablero ha cambiado de tamaño y aún no se ha recolocado la vista. */
  const resized = () => !!host && placed && (host.clientWidth !== width || host.clientHeight !== height);

  // Se pone o se quita el teclado, o se pliega el aparato: ningún dedo queda
  // apuntado y lo que estaba a medias no se pierde.
  let wasTablet = tablet.on;
  $effect(() => {
    const now = tablet.on;
    untrack(() => {
      if (now === wasTablet) return;
      wasTablet = now;
      finish();
      touch.reset();
      host?.removeAttribute('data-palm');
      inks = false;
      edge = savedEdge();
    });
  });

  /** El último toque fuera del lienzo, y si entonces era la palma. */
  let press = { type: '', at: 0, palm: false };
  function onAnyDown(e: PointerEvent) {
    if (!tablet.on || e.target === canvas) return;
    press = { type: e.pointerType, at: performance.now(), palm: e.pointerType === 'touch' && touch.palm };
  }

  /** Mientras se dibuja con lápiz, la mano apoyada no pulsa nada. */
  function onAnyClick(e: MouseEvent) {
    // `detail` es 0 si viene del teclado o de un programa.
    if (!tablet.on || e.target === canvas || e.detail === 0) return;
    const type = (e as PointerEvent).pointerType || press.type;
    if (type !== 'touch') return;
    const palm = touch.penDown || (press.type === 'touch' ? press.palm || touch.penAt > press.at : touch.palm);
    if (!palm) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  }

  /** Un dedo que empezó en el lienzo puede levantarse en cualquier sitio. */
  function onAnyUp(e: PointerEvent) {
    if (touch.holds(e.pointerId)) onPointerUp(e);
  }

  // ── Ratón ───────────────────────────────────────────────────────────

  function pick(x: number, y: number): Item | null {
    const tolerance = (tablet.on && touch.finger ? 14 : 6) / camera.zoom;
    const stack = ordered();
    for (let i = stack.length - 1; i >= 0; i--) {
      if (hit(stack[i], x, y, tolerance)) return stack[i];
    }
    return null;
  }

  function updateCursor() {
    if (gesture?.kind === 'pan') cursorStyle = 'grabbing';
    else if (tool === 'hand' || spaceHeld) cursorStyle = 'grab';
    else if (tool === 'eraser') cursorStyle = 'none';
    else if (tool === 'select') {
      const g = gesture;
      const held: Handle | null =
        g?.kind === 'scale' || g?.kind === 'rotate' || g?.kind === 'end' ? g : hover;
      if (g?.kind === 'move') cursorStyle = 'move';
      else if (held?.kind === 'rotate') cursorStyle = g ? 'grabbing' : 'grab';
      else if (held?.kind === 'end') cursorStyle = 'crosshair';
      else if (held?.kind === 'scale') {
        // La flecha del cursor sigue al tirador, también con el recuadro girado.
        const turn = g?.kind === 'scale' ? g.frame.r : (selectionFrame()?.r ?? 0);
        const angle = Math.atan2(held.hy, held.hx) + turn;
        const names = ['ew-resize', 'nwse-resize', 'ns-resize', 'nesw-resize'];
        cursorStyle = names[((Math.round(angle / (Math.PI / 4)) % 4) + 4) % 4];
      } else cursorStyle = 'default';
    }
    else if (tool === 'text') cursorStyle = 'text';
    else cursorStyle = 'crosshair';
  }

  function onPointerDown(e: PointerEvent) {
    let panning = false;
    if (tablet.on) {
      const { sx, sy } = local(e);
      const what = touch.down(e, { x: sx, y: sy }, fingerPaints);
      inks = false;
      host?.toggleAttribute('data-palm', touch.penDown);
      if (what === 'ignore') return;
      panning = what === 'pan';
    }
    if (!canvas || gesture) return;
    if (editing) {
      finishText();
      return;
    }
    const { sx, sy } = local(e);
    const at = toWorld(sx, sy);
    canvas.setPointerCapture(e.pointerId);
    arrived.clear();
    sent.clear();
    slip = null;
    held = at;

    if (e.button === 1 || e.button === 2 || tool === 'hand' || spaceHeld || panning) {
      gesture = { kind: 'pan', sx, sy, cx: camera.x, cy: camera.y };
    } else if (e.button !== 0) {
      return;
    } else if (tool === 'eraser') {
      selected.clear();
      syncFlags();
      const g: Gesture = {
        kind: 'erase',
        x: at.x,
        y: at.y,
        before: new Map(),
        after: new Map(),
        pending: new Map(),
        timer: undefined,
      };
      gesture = g;
      eraseTo(g, at.x, at.y);
    } else if (tool === 'select' && !e.shiftKey && handleAt(at.x, at.y)) {
      const handle = handleAt(at.x, at.y)!;
      const originals = copies();
      const f = selectionFrame();
      if (handle.kind === 'end') {
        gesture = { kind: 'end', which: handle.which, originals, moved: false };
        const { x, y, w, h } = originals[0];
        held = handle.which === 1 ? { x: x + w, y: y + h } : { x, y };
      } else if (handle.kind === 'rotate' && f) {
        gesture = {
          kind: 'rotate',
          frame: f,
          from: Math.atan2(at.y - f.cy, at.x - f.cx),
          single: originals.length === 1,
          originals,
          moved: false,
        };
      } else if (handle.kind === 'scale' && f) {
        const q = spin(at.x, at.y, f.cx, f.cy, -f.r);
        gesture = {
          kind: 'scale',
          hx: handle.hx,
          hy: handle.hy,
          frame: f,
          grab: {
            x: q.x - f.cx - (handle.hx * f.w) / 2,
            y: q.y - f.cy - (handle.hy * f.h) / 2,
          },
          even: evenOnly(),
          originals,
          moved: false,
        };
      }
    } else if (tool === 'select') {
      const item = pick(at.x, at.y);
      if (item) {
        if (e.shiftKey) {
          if (selected.has(item.id)) selected.delete(item.id);
          else selected.add(item.id);
        } else if (!selected.has(item.id)) {
          selected.clear();
          selected.add(item.id);
        }
        const originals = [...selected].flatMap((id) => {
          const it = items.get(id);
          return it ? [{ ...it }] : [];
        });
        if (originals.length) gesture = { kind: 'move', ox: at.x, oy: at.y, originals, moved: false };
      } else {
        const keep = new Set(e.shiftKey ? selected : []);
        if (!e.shiftKey) selected.clear();
        gesture = { kind: 'marquee', ox: at.x, oy: at.y, box: { x: at.x, y: at.y, w: 0, h: 0 }, keep };
      }
      syncFlags();
    } else if (tool === 'text') {
      // El texto se abre al soltar (`onClick`): si se abriera ya, el propio
      // clic le quitaría el foco al cuadro recién puesto.
      canvas.releasePointerCapture(e.pointerId);
      return;
    } else {
      selected.clear();
      syncFlags();
      const item: Item = {
        id: newId(),
        t: tool as Shape,
        x: at.x,
        y: at.y,
        w: 0,
        h: 0,
        color,
        size: STROKES[sizeIndex],
        z: topZ(),
      };
      if (tool === 'pen') item.pts = [0, 0];
      gesture = { kind: 'draw', item, ox: at.x, oy: at.y, points: [at.x, at.y] };
    }
    updateCursor();
    invalidate();
  }

  function onPointerMove(e: PointerEvent) {
    if (!canvas) return;
    const { sx, sy } = local(e);
    if (tablet.on) {
      // Al girar, el dedo cae en otro punto del tablero: el trazo acaba aquí.
      if (gesture && resized()) touch.stop();
      if (touch.move(e, { x: sx, y: sy })) return;
    }
    let at = toWorld(sx, sy);
    pointer = at;
    const g = gesture;
    if (tablet.on && touch.finger && g && 'originals' in g) {
      // Un toque tembloroso no arrastra, y al arrancar nada da un salto.
      if (!g.moved && touch.still) return;
      slip ??= { x: at.x - held.x, y: at.y - held.y };
      at = { x: at.x - slip.x, y: at.y - slip.y };
    }
    if (g?.kind === 'pan') {
      camera.x = g.cx + (sx - g.sx);
      camera.y = g.cy + (sy - g.sy);
      pointer = toWorld(sx, sy);
      placeEditor();
    } else if (g?.kind === 'draw') {
      const item = g.item;
      if (item.t === 'pen') {
        for (const spot of trail(e, at)) {
          const n = g.points.length;
          // Se salta lo que apenas se mueve: menos puntos y trazo más limpio.
          if (Math.hypot(spot.x - g.points[n - 2], spot.y - g.points[n - 1]) >= 1.5 / camera.zoom && n < 8000) {
            g.points.push(spot.x, spot.y);
            layoutPen(item, g.points);
          }
        }
      } else if (item.t === 'line' || item.t === 'arrow') {
        item.w = at.x - g.ox;
        item.h = at.y - g.oy;
        if (e.shiftKey) snapAngle(item);
      } else {
        let w = at.x - g.ox;
        let h = at.y - g.oy;
        if (e.shiftKey) {
          const side = Math.max(Math.abs(w), Math.abs(h));
          w = Math.sign(w || 1) * side;
          h = Math.sign(h || 1) * side;
        }
        item.x = Math.min(g.ox, g.ox + w);
        item.y = Math.min(g.oy, g.oy + h);
        item.w = Math.abs(w);
        item.h = Math.abs(h);
      }
    } else if (g?.kind === 'move') {
      const dx = at.x - g.ox;
      const dy = at.y - g.oy;
      if (!g.moved && !slip && Math.hypot(dx, dy) * camera.zoom < 3) return;
      g.moved = true;
      for (const original of g.originals) {
        items.set(original.id, { ...original, x: original.x + dx, y: original.y + dy });
      }
    } else if (g?.kind === 'scale') {
      const f = g.frame;
      const q = spin(at.x, at.y, f.cx, f.cy, -f.r);
      const qx = q.x - f.cx - g.grab.x;
      const qy = q.y - f.cy - g.grab.y;
      // El lado contrario al tirador se queda donde está.
      const ax = (-g.hx * f.w) / 2;
      const ay = (-g.hy * f.h) / 2;
      const flatX = f.w < 1e-6;
      const flatY = f.h < 1e-6;
      let sx = g.hx && !flatX ? (qx - ax) / (g.hx * f.w) : 1;
      let sy = g.hy && !flatY ? (qy - ay) / (g.hy * f.h) : 1;
      if (g.even || e.shiftKey) {
        const both = g.hx !== 0 && g.hy !== 0 && !flatX && !flatY;
        const s = Math.max(both ? Math.max(sx, sy) : g.hx && !flatX ? sx : sy, 0.02);
        sx = sy = s;
      } else {
        // Se puede cruzar al otro lado, pero no dejarlo en nada.
        if (Math.abs(sx) < 0.02) sx = sx < 0 ? -0.02 : 0.02;
        if (Math.abs(sy) < 0.02) sy = sy < 0 ? -0.02 : 0.02;
      }
      const anchor = spin(f.cx + ax, f.cy + ay, f.cx, f.cy, f.r);
      g.moved = true;
      for (const original of g.originals) {
        items.set(original.id, scaled(original, anchor.x, anchor.y, sx, sy, f.r));
      }
    } else if (g?.kind === 'rotate') {
      const f = g.frame;
      let delta = Math.atan2(at.y - f.cy, at.x - f.cx) - g.from;
      if (e.shiftKey) {
        // Con Mayús, de 15 en 15 grados: un elemento solo cuadra con la vertical.
        const step = Math.PI / 12;
        delta = g.single
          ? Math.round((f.r + delta) / step) * step - f.r
          : Math.round(delta / step) * step;
      }
      g.moved = true;
      for (const original of g.originals) {
        items.set(original.id, turned(original, f.cx, f.cy, delta));
      }
    } else if (g?.kind === 'end') {
      const original = g.originals[0];
      // La punta que no se agarra se queda quieta.
      const fixed =
        g.which === 1
          ? { x: original.x, y: original.y }
          : { x: original.x + original.w, y: original.y + original.h };
      const vector = { ...original, w: at.x - fixed.x, h: at.y - fixed.y };
      if (e.shiftKey) snapAngle(vector);
      g.moved = true;
      items.set(
        original.id,
        g.which === 1
          ? { ...original, w: vector.w, h: vector.h }
          : { ...original, x: fixed.x + vector.w, y: fixed.y + vector.h, w: -vector.w, h: -vector.h },
      );
    } else if (g?.kind === 'erase') {
      eraseTo(g, at.x, at.y);
    } else if (g?.kind === 'marquee') {
      g.box = {
        x: Math.min(g.ox, at.x),
        y: Math.min(g.oy, at.y),
        w: Math.abs(at.x - g.ox),
        h: Math.abs(at.y - g.oy),
      };
      selected.clear();
      for (const id of g.keep) selected.add(id);
      for (const item of items.values()) {
        if (intersects(outer(item), g.box)) selected.add(item.id);
      }
      selectedCount = selected.size;
    }
    if (!g && tool === 'select') {
      const now = handleAt(at.x, at.y);
      if (JSON.stringify(now) !== JSON.stringify(hover)) {
        hover = now;
        updateCursor();
      }
    }
    if (g || tool === 'eraser') invalidate();
    live();
  }

  /**
   * Por dónde ha pasado desde el último aviso. El lápiz de una tableta mide
   * mucho más a menudo de lo que se pinta: sin eso, las curvas salen a trozos.
   */
  function trail(e: PointerEvent, at: { x: number; y: number }) {
    const spots = tablet.on ? (e.getCoalescedEvents?.() ?? []) : [];
    if (spots.length < 2) return [at];
    return spots.map((spot) => {
      const { sx, sy } = local(spot);
      return toWorld(sx, sy);
    });
  }

  function layoutPen(item: Item, points: number[]) {
    Object.assign(item, penBox(points));
  }

  /** Con Mayús, las líneas van en ángulos de 15 grados. */
  function snapAngle(item: { w: number; h: number }) {
    const length = Math.hypot(item.w, item.h);
    const step = Math.PI / 12;
    const angle = Math.round(Math.atan2(item.h, item.w) / step) * step;
    item.w = Math.cos(angle) * length;
    item.h = Math.sin(angle) * length;
  }

  function onPointerUp(e: PointerEvent) {
    if (tablet.on) {
      const other = touch.up(e);
      host?.toggleAttribute('data-palm', touch.penDown);
      if (other) return;
    }
    if (!gesture) return;
    if (canvas?.hasPointerCapture(e.pointerId)) canvas.releasePointerCapture(e.pointerId);
    finish();
  }

  /** Da por bueno lo que se tenía a medias. */
  function finish() {
    const g = gesture;
    if (!g) return;
    gesture = null;
    if (g.kind === 'draw') {
      const item = g.item;
      const tiny = Math.hypot(item.w, item.h) * camera.zoom < 4;
      if (item.t === 'pen' || !tiny) {
        commit(new Map([[item.id, item]]));
        // Tras una figura se vuelve a seleccionar; el lápiz sigue dibujando.
        if (item.t !== 'pen') {
          tool = 'select';
          selected.clear();
          selected.add(item.id);
          syncFlags();
        }
      }
    } else if (g.kind === 'erase') {
      flushErase(g);
      // Lo que nació y murió en la misma pasada no cuenta como cambio.
      for (const [id, item] of g.after) {
        if (item === null && g.before.get(id) === null) {
          g.after.delete(id);
          g.before.delete(id);
        }
      }
      if (g.after.size > 0) {
        undoStack.push({ before: g.before, after: g.after });
        if (undoStack.length > 200) undoStack.shift();
        redoStack.length = 0;
      }
      syncFlags();
    } else if (
      (g.kind === 'move' || g.kind === 'scale' || g.kind === 'rotate' || g.kind === 'end') &&
      g.moved
    ) {
      const after = new Map<string, Item | null>();
      const before = new Map<string, Item | null>();
      for (const original of g.originals) {
        const now = items.get(original.id);
        if (!now) continue;
        after.set(original.id, now);
        before.set(original.id, original);
      }
      undoStack.push({ before, after });
      redoStack.length = 0;
      push(after);
    }
    updateCursor();
    invalidate();
    // Lo que tenía a medias ya no lo está: que los demás dejen de verlo.
    if (peers.size) sendLive();
  }

  function onClick(e: MouseEvent) {
    if (tool !== 'text' || e.button !== 0 || editing) return;
    const { sx, sy } = local(e);
    const at = toWorld(sx, sy);
    const item = pick(at.x, at.y);
    void startText(at.x, at.y, item?.t === 'text' ? item : undefined);
  }

  function onDoubleClick(e: MouseEvent) {
    const { sx, sy } = local(e);
    const at = toWorld(sx, sy);
    const item = pick(at.x, at.y);
    if (item?.t === 'text') void startText(at.x, at.y, item);
    else if (!item && tool === 'select') void startText(at.x, at.y);
  }

  function onWheel(e: WheelEvent) {
    e.preventDefault();
    const { sx, sy } = local(e);
    if (e.ctrlKey || e.metaKey) {
      zoomAt(sx, sy, camera.zoom * Math.exp(-e.deltaY * 0.0022));
    } else {
      const unit = e.deltaMode === 1 ? 32 : 1;
      camera.x -= (e.shiftKey ? e.deltaY : e.deltaX) * unit;
      camera.y -= (e.shiftKey ? 0 : e.deltaY) * unit;
      placeEditor();
      invalidate();
    }
  }

  function zoomBy(factor: number) {
    zoomAt(width / 2, height / 2, camera.zoom * factor);
  }

  // ── Teclado ─────────────────────────────────────────────────────────

  /** Se está escribiendo en un cuadro de texto: las teclas son suyas. */
  function writing(e: Event): boolean {
    const el = e.target as HTMLElement | null;
    return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
  }

  function onKeyDown(e: KeyboardEvent) {
    if (app.dialog || writing(e)) return;
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    if (mod && k === 'z') {
      e.preventDefault();
      if (e.shiftKey) redo();
      else undo();
    } else if (mod && k === 'y') {
      e.preventDefault();
      redo();
    } else if (mod && k === 'a') {
      e.preventDefault();
      tool = 'select';
      selected.clear();
      for (const id of items.keys()) selected.add(id);
      syncFlags();
      invalidate();
    } else if (mod && k === 'd') {
      e.preventDefault();
      duplicate();
    } else if (mod) {
      return;
    } else if (e.key.startsWith('Arrow') && selected.size > 0) {
      e.preventDefault();
      // De punto en punto de pantalla; con Mayús, de diez en diez.
      const step = (e.shiftKey ? 10 : 1) / camera.zoom;
      nudge(
        e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0,
        e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0,
      );
    } else if ((e.key === ']' || e.key === '[') && selected.size > 0) {
      e.preventDefault();
      restack(e.key === ']');
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault();
      removeSelected();
    } else if (e.key === 'Escape') {
      selected.clear();
      tool = 'select';
      syncFlags();
      invalidate();
    } else if (e.key === ' ') {
      e.preventDefault();
      spaceHeld = true;
    } else {
      const match = TOOLS.find((entry) => entry.key.toLowerCase() === k);
      if (!match) return;
      tool = match.id;
      if (tool === 'eraser') {
        selected.clear();
        syncFlags();
      }
    }
    hover = null;
    updateCursor();
    invalidate();
  }

  // ── Imágenes: pegadas, soltadas o elegidas ──────────────────────────

  /** Cuántas imágenes se ponen de una vez, como mucho. */
  const MAX_IMAGES = 8;
  let filePicker = $state<HTMLInputElement>();
  let dropping = $state(false);
  let adding = $state(false);

  /** Pone imágenes en el tablero, centradas en `at` o en lo que se ve. */
  async function addImages(files: File[], at?: { x: number; y: number }) {
    const images = files.filter((file) => file.type.startsWith('image/'));
    if (images.length === 0) {
      if (files.length > 0) app.notify(t('Al tablero solo se pueden añadir imágenes.'), 'error');
      return;
    }
    if (images.length > MAX_IMAGES) {
      app.notify(
        t('Se pueden añadir hasta {max} imágenes a la vez.', { max: MAX_IMAGES }),
        'error',
      );
    }
    finishText();
    adding = true;
    const center = at ?? toWorld(width / 2, height / 2);
    const after = new Map<string, Item | null>();
    let z = topZ();
    let failed = 0;
    try {
      for (const file of images.slice(0, MAX_IMAGES)) {
        const made = await toPicture(file);
        if (!made) {
          failed++;
          continue;
        }
        // A su tamaño, salvo que no quepa en lo que se ve.
        const scale = Math.min(
          1,
          (width * 0.7) / camera.zoom / made.w,
          (height * 0.7) / camera.zoom / made.h,
        );
        const w = made.w * scale;
        const h = made.h * scale;
        // Varias a la vez quedan escalonadas, para que se vean todas.
        const shift = (after.size * 24) / camera.zoom;
        const id = newId();
        after.set(id, {
          id,
          t: 'image',
          x: center.x - w / 2 + shift,
          y: center.y - h / 2 + shift,
          w,
          h,
          src: made.src,
          color: COLORS[0],
          size: 1,
          z: z++,
        });
      }
    } finally {
      adding = false;
    }
    if (failed > 0) {
      app.notify(
        failed === 1
          ? t('No se pudo leer una imagen.')
          : t('No se pudieron leer {n} imágenes.', { n: failed }),
        'error',
      );
    }
    if (after.size === 0) return;
    commit(after);
    // Quedan seleccionadas, listas para moverlas a su sitio.
    tool = 'select';
    selected.clear();
    for (const id of after.keys()) selected.add(id);
    syncFlags();
    updateCursor();
    invalidate();
  }

  function onPaste(e: ClipboardEvent) {
    if (app.dialog || writing(e)) return;
    const pasted = Array.from(e.clipboardData?.files ?? []);
    if (pasted.some((file) => file.type.startsWith('image/'))) {
      e.preventDefault();
      void addImages(pasted, pointer ?? undefined);
    } else if (clip && e.clipboardData?.getData('text/plain') === clip.token) {
      // Lo copiado en un tablero: cae bajo el cursor, o junto al original.
      e.preventDefault();
      addCopies(clip.items, pointer ?? undefined);
    }
  }

  const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files');

  function onDrop(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.stopPropagation();
    dropping = false;
    const { sx, sy } = local(e);
    void addImages(Array.from(e.dataTransfer?.files ?? []), toWorld(sx, sy));
  }

  // En la app, quien ve los archivos arrastrados es la ventana, no la página.
  onMount(() => {
    if (!inTauri) return;
    let stop: (() => void) | undefined;
    let gone = false;
    void getCurrentWebview()
      .onDragDropEvent(async (event) => {
        const drag = event.payload;
        if (drag.type === 'enter' || drag.type === 'over') {
          dropping = true;
          return;
        }
        dropping = false;
        if (drag.type !== 'drop' || drag.paths.length === 0) return;
        // La ventana da el punto en píxeles de pantalla; la página, en los suyos.
        const ratio = window.devicePixelRatio || 1;
        const rect = canvas!.getBoundingClientRect();
        const sx = drag.position.x / ratio - rect.left;
        const sy = drag.position.y / ratio - rect.top;
        const inside = sx >= 0 && sy >= 0 && sx <= rect.width && sy <= rect.height;
        const read: File[] = [];
        for (const path of drag.paths.slice(0, MAX_IMAGES + 1)) {
          try {
            read.push(await fromDroppedPath(path));
          } catch (e) {
            app.notify(errorText(e), 'error');
          }
        }
        void addImages(read, inside ? toWorld(sx, sy) : undefined);
      })
      .then((unlisten) => {
        if (gone) unlisten();
        else stop = unlisten;
      });
    return () => {
      gone = true;
      stop?.();
    };
  });

  function onKeyUp(e: KeyboardEvent) {
    if (e.key === ' ') {
      spaceHeld = false;
      updateCursor();
    }
  }

  function chooseTool(next: Tool) {
    finishText();
    tool = next;
    hover = null;
    if (next === 'eraser') {
      selected.clear();
      syncFlags();
    }
    updateCursor();
    invalidate();
  }

  // ── Vida del tablero ────────────────────────────────────────────────

  onMount(() => {
    ctx = canvas!.getContext('2d');
    onPictureReady(invalidate);
    font = getComputedStyle(document.body).fontFamily || 'sans-serif';

    const resize = new ResizeObserver(() => {
      if (!canvas || !host) return;
      if (tablet.on && gesture && resized()) touch.stop();
      const ratio = window.devicePixelRatio || 1;
      // Al girar la tableta, lo que estaba en el centro sigue en el centro.
      if (tablet.on && placed && !editing) {
        camera.x += (host.clientWidth - width) / 2;
        camera.y += (host.clientHeight - height) / 2;
      }
      width = host.clientWidth;
      height = host.clientHeight;
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
      if (tablet.on && editing) {
        // Ha salido el teclado: lo que se escribe sube con él.
        const foot = editing.y * camera.zoom + camera.y + (editor?.offsetHeight ?? 0);
        if (foot > height - 90) camera.y -= foot - height + 90;
        placeEditor();
      }
      if (!placed && !loading && width > 0) {
        placed = true;
        fit();
      }
      invalidate();
    });
    resize.observe(host!);

    const listener = (event: BoardEvent) => {
      if (event.type === 'items') onRemote(event.items);
      else onLive(event.peer, event.data);
    };
    app.boardListener = listener;

    call<BoardEntry[]>('board', target)
      .then((entries) => {
        onRemote(entries);
        loading = false;
        if (!placed && width > 0) {
          placed = true;
          fit();
        }
        zoomShown = Math.round(camera.zoom * 100);
      })
      .catch((e) => {
        loading = false;
        app.notify(errorText(e), 'error');
      });

    // Al entrar se saluda, y cada poco se repite por si alguien llega luego.
    sendLive({ hi: true });
    const heartbeat = setInterval(() => {
      const now = Date.now();
      let gone = false;
      for (const [id, peer] of peers) {
        if (now - peer.seen > PEER_TTL_MS) {
          peers.delete(id);
          gone = true;
        }
      }
      if (gone) {
        refreshOthers();
        invalidate();
      }
      sendLive();
    }, HEARTBEAT_MS);

    frame = requestAnimationFrame(render);
    updateCursor();

    return () => {
      cancelAnimationFrame(frame);
      clearInterval(heartbeat);
      clearTimeout(liveTimer);
      resize.disconnect();
      if (app.boardListener === listener) app.boardListener = null;
      cameras.set(key, { ...camera });
      call('boardLive', { ...target, data: JSON.stringify({ bye: true }) }).catch(() => {});
    };
  });
</script>

<svelte:window
  onkeydown={onKeyDown}
  onkeyup={onKeyUp}
  onpointerdowncapture={onAnyDown}
  onclickcapture={onAnyClick}
  onpointerup={onAnyUp}
  onpointercancel={onAnyUp}
  onpaste={onPaste}
  oncopy={(e) => onCopy(e)}
  oncut={(e) => onCopy(e, true)}
/>

{#snippet swatches()}
    <div class="swatches" role="group" aria-label={t('Color')}>
      {#each COLORS as c (c)}
        <button
          class="swatch"
          class:on={color === c}
          style:--c={c}
          onclick={() => restyle({ color: c })}
          aria-label={t('Color {color}', { color: c })}
          aria-pressed={color === c}
        ></button>
      {/each}
    </div>
{/snippet}
{#snippet widths()}
    <div class="sizes" role="group" aria-label={tool === 'eraser' ? t('Tamaño del borrador') : t('Grosor')}>
      {#each SIZE_NAMES as sizeName, i (i)}
        {@const name = sizeName()}
        <button
          class="tool size"
          class:on={sizeIndex === i}
          onclick={() => restyle({ sizeIndex: i })}
          title={name}
          aria-label={name}
          aria-pressed={sizeIndex === i}
        >
          <span class="dot" style:width="{4 + i * 4}px" style:height="{4 + i * 4}px"></span>
        </button>
      {/each}
    </div>
{/snippet}
{#snippet selection()}
      <div class="tools">
        <button class="tool" onclick={duplicate} title={t('Duplicar (Ctrl+D)')} aria-label={t('Duplicar')}>
          <Icon name="copy" size={18} />
        </button>
        <button
          class="tool"
          onclick={() => restack(true)}
          title={t('Traer al frente (])')}
          aria-label={t('Traer al frente')}
        >
          <Icon name="toFront" size={18} />
        </button>
        <button
          class="tool"
          onclick={() => restack(false)}
          title={t('Enviar al fondo ([)')}
          aria-label={t('Enviar al fondo')}
        >
          <Icon name="toBack" size={18} />
        </button>
      </div>
      <button class="tool danger" onclick={removeSelected} title={t('Eliminar (Supr)')} aria-label={t('Eliminar')}>
        <Icon name="trash" size={18} />
      </button>
{/snippet}
{#snippet history(size: number)}
    <button class="tool" onclick={undo} disabled={!canUndo} title={t('Deshacer (Ctrl+Z)')} aria-label={t('Deshacer')}>
      <Icon name="undo" {size} />
    </button>
    <button
      class="tool"
      onclick={redo}
      disabled={!canRedo}
      title={t('Rehacer (Ctrl+Mayús+Z)')}
      aria-label={t('Rehacer')}
    >
      <Icon name="redo" {size} />
    </button>
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="board"
  role="region"
  aria-label={t('Tablero')}
  class:dropping
  data-bar={edge}
  bind:this={host}
  ondragenter={(e) => hasFiles(e) && (dropping = true)}
  ondragover={(e) => hasFiles(e) && e.preventDefault()}
  ondragleave={(e) => {
    if (!host?.contains(e.relatedTarget as Node | null)) dropping = false;
  }}
  ondrop={onDrop}
>
  <input
    class="file"
    type="file"
    accept="image/png,image/jpeg,image/webp,image/gif,image/avif,image/bmp"
    multiple
    tabindex="-1"
    aria-hidden="true"
    bind:this={filePicker}
    onchange={(e) => {
      const chosen = Array.from(e.currentTarget.files ?? []);
      e.currentTarget.value = '';
      void addImages(chosen);
    }}
  />
  <canvas
    bind:this={canvas}
    use:drags
    style:cursor={cursorStyle}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onpointerleave={() => {
      if (gesture) return;
      pointer = null;
      hover = null;
      invalidate();
      if (peers.size) sendLive();
    }}
    onclick={onClick}
    ondblclick={onDoubleClick}
    onwheel={onWheel}
    oncontextmenu={(e) => e.preventDefault()}
  ></canvas>

  {#if editing}
    <textarea
      class="editor"
      bind:this={editor}
      bind:value={editing.value}
      style:color={editing.color}
      rows="1"
      spellcheck={spell.on}
      placeholder={t('Escribe…')}
      oninput={placeEditor}
      onblur={finishText}
      onkeydown={(e) => {
        if (e.key === 'Escape' || (e.key === 'Enter' && (e.ctrlKey || e.metaKey))) {
          e.preventDefault();
          finishText();
        }
      }}
    ></textarea>
  {/if}

  {#if loading}
    <Skeleton shape="blank" />
  {/if}

  {#if barDrag}
    <div class="drop" data-edge={barDrag.target}></div>
  {/if}
  <div
    class="toolbar"
    class:dragging={barDrag}
    data-edge={edge}
    bind:this={bar}
    style:left={barDrag ? `${barDrag.x}px` : undefined}
    style:top={barDrag ? `${barDrag.y}px` : undefined}
    role="toolbar"
    aria-label={t('Herramientas')}
    aria-orientation={edge === 'left' || edge === 'right' ? 'vertical' : 'horizontal'}
  >
    <button
      class="grip"
      use:drags
      onpointerdown={onGripDown}
      onpointermove={onGripMove}
      onpointerup={onGripUp}
      onpointercancel={onGripUp}
      onkeydown={onGripKey}
      title={t('Arrastra la barra a otra orilla')}
      aria-label={t('Mover la barra: arrástrala a otra orilla o usa las flechas')}
    >
      <Icon name="grip" size={16} />
    </button>
    <div class="tools">
      {#each TOOLS as entry (entry.id)}
        <button
          class="tool"
          class:on={tool === entry.id}
          onclick={() => chooseTool(entry.id)}
          title="{entry.label()} ({entry.key})"
          aria-label={entry.label()}
          aria-pressed={tool === entry.id}
        >
          <Icon name={entry.icon} size={18} />
        </button>
      {/each}
      <button
        class="tool"
        onclick={() => filePicker?.click()}
        disabled={adding}
        title={t('Añadir imagen (también puedes pegarla o soltarla aquí)')}
        aria-label={t('Añadir imagen')}
      >
        <Icon name="image" size={18} />
      </button>
    </div>
    {#if tablet.on}
      <span class="rule"></span>
      <button
        class="tool"
        onclick={() => (inks = !inks)}
        aria-label={t('Color y grosor')}
        aria-expanded={inks}
      >
        <span class="ink" style:--c={color}></span>
      </button>
      {#if inks}
        <div class="inks">
          {@render swatches()}
          {@render widths()}
        </div>
      {/if}
      <span class="rule"></span>
      <div class="tools">{@render history(20)}</div>
    {:else}
    <span class="rule"></span>
    {@render swatches()}
    <span class="rule"></span>
    {@render widths()}
    {#if selectedCount > 0}
      <span class="rule"></span>
      {@render selection()}
    {/if}
    {/if}
  </div>
  {#if tablet.on && selectedCount > 0}
    <div class="picked">{@render selection()}</div>
  {/if}

  <div class="corner">
    {#if tablet.on}
      {#if penKnown}
        <button
          class="tool"
          class:on={fingerPaints}
          onclick={() => (fingerPaints = !fingerPaints)}
          aria-label={t('Dibujar también con el dedo')}
          aria-pressed={fingerPaints}
        >
          <Icon name="hand" size={20} />
        </button>
        <span class="sep"></span>
      {/if}
    {:else}
    {@render history(15)}
    <span class="sep"></span>
    {/if}
    <button class="tool" onclick={() => zoomBy(1 / 1.25)} title={t('Alejar')} aria-label={t('Alejar')}>
      <Icon name="minus" size={15} />
    </button>
    <button class="zoom" onclick={fit} title={t('Encuadrar todo')}>{zoomShown}%</button>
    <button class="tool" onclick={() => zoomBy(1.25)} title={t('Acercar')} aria-label={t('Acercar')}>
      <Icon name="plus" size={15} />
    </button>
  </div>

  {#if others.length > 0}
    <div class="people" aria-label={t('En el tablero ahora')}>
      {#each others as person (person.id)}
        <span class="person" style:--c={person.color} title={t('{name} está en el tablero', { name: person.name })}>
          {person.name}
        </span>
      {/each}
    </div>
  {/if}
</div>

<style>
  .board {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    background: var(--canvas);
    animation: fade-in var(--enter);
  }
  .file {
    display: none;
  }
  /* Algo arrastrado encima: el borde dice que aquí se puede soltar. */
  .board.dropping::after {
    content: '';
    position: absolute;
    inset: var(--s-2);
    border: 2px dashed var(--accent);
    border-radius: var(--r-md);
    background: var(--accent-soft);
    pointer-events: none;
  }
  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
    touch-action: none;
  }
  .editor {
    position: absolute;
    margin: 0;
    padding: 0;
    border: 0;
    outline: 1px dashed var(--n-5);
    outline-offset: 4px;
    background: none;
    resize: none;
    overflow: hidden;
    white-space: pre;
    font-family: var(--font);
    line-height: 1.25;
  }
  .editor::placeholder {
    color: var(--n-6);
  }
  .toolbar,
  .corner,
  .people {
    position: absolute;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: var(--s-1);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
  }
  /* Una sola barra, pegada a la orilla que se elija. Arriba y abajo va
     tumbada; a los lados, de pie y de dos en fondo para no ser tan alta. */
  .toolbar {
    gap: var(--s-1);
    max-width: calc(100% - 2 * var(--s-3));
    max-height: calc(100% - 2 * var(--s-3));
    flex-wrap: wrap;
    justify-content: center;
  }
  /* Centrada con márgenes y no con `left: 50%`, que le dejaría solo medio
     tablero de ancho y la partiría en dos filas. */
  .toolbar[data-edge='top'],
  .toolbar[data-edge='bottom'] {
    left: var(--s-3);
    right: var(--s-3);
    width: fit-content;
    margin-inline: auto;
  }
  .toolbar[data-edge='top'] {
    top: var(--s-3);
  }
  .toolbar[data-edge='bottom'] {
    bottom: var(--s-3);
  }
  .toolbar[data-edge='left'],
  .toolbar[data-edge='right'] {
    top: var(--s-3);
    bottom: var(--s-3);
    height: fit-content;
    margin-block: auto;
    flex-direction: column;
  }
  .toolbar[data-edge='left'] {
    left: var(--s-3);
  }
  .toolbar[data-edge='right'] {
    right: var(--s-3);
  }
  /* Arrastrándola sigue al puntero, con la forma que tenía. */
  .toolbar.dragging {
    right: auto;
    bottom: auto;
    margin: 0;
    opacity: 0.92;
    z-index: 2;
  }
  .grip {
    display: grid;
    place-items: center;
    width: 20px;
    height: 34px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    cursor: grab;
    touch-action: none;
  }
  .grip:hover {
    background: var(--n-3);
    color: var(--n-7);
  }
  .dragging .grip {
    cursor: grabbing;
  }
  .toolbar[data-edge='left'] .grip,
  .toolbar[data-edge='right'] .grip {
    width: 100%;
    height: 18px;
  }
  .toolbar[data-edge='left'] .grip :global(svg),
  .toolbar[data-edge='right'] .grip :global(svg) {
    transform: rotate(90deg);
  }
  .tools {
    display: flex;
    gap: 2px;
  }
  .toolbar[data-edge='left'] .tools,
  .toolbar[data-edge='right'] .tools {
    display: grid;
    grid-template-columns: repeat(2, 34px);
  }
  .rule {
    align-self: stretch;
    width: 1px;
    margin: var(--s-1) var(--s-1);
    background: var(--line-strong);
  }
  .toolbar[data-edge='left'] .rule,
  .toolbar[data-edge='right'] .rule {
    width: auto;
    height: 1px;
    margin: var(--s-1) 0;
  }
  /* Dónde caería la barra si se suelta ahora. */
  .drop {
    position: absolute;
    border-radius: var(--r-full);
    background: var(--accent);
    opacity: 0.7;
    pointer-events: none;
  }
  .drop[data-edge='top'],
  .drop[data-edge='bottom'] {
    left: 25%;
    right: 25%;
    height: 4px;
  }
  .drop[data-edge='top'] {
    top: var(--s-1);
  }
  .drop[data-edge='bottom'] {
    bottom: var(--s-1);
  }
  .drop[data-edge='left'],
  .drop[data-edge='right'] {
    top: 25%;
    bottom: 25%;
    width: 4px;
  }
  .drop[data-edge='left'] {
    left: var(--s-1);
  }
  .drop[data-edge='right'] {
    right: var(--s-1);
  }
  /* Deshacer y el zoom dejan sitio a la barra: van a la esquina de abajo a
     la izquierda, salvo con la barra abajo o a la izquierda. */
  .corner {
    left: var(--s-3);
    bottom: var(--s-3);
  }
  /* Más pequeña que la de dibujar: se usa menos. El número tiene sitio para
     «800%», así la barra no cambia de ancho. */
  .corner {
    padding: 3px;
  }
  .corner .tool {
    width: 28px;
    height: 28px;
  }
  .corner .zoom {
    width: 44px;
    min-width: 0;
    height: 28px;
    padding: 0;
    font-size: var(--t-2xs);
  }
  .corner .sep {
    height: 16px;
    margin: 0 3px;
  }
  .board[data-bar='bottom'] .corner {
    top: var(--s-3);
    bottom: auto;
  }
  .board[data-bar='left'] .corner {
    left: auto;
    right: var(--s-3);
  }
  .board[data-bar='right'] .people {
    right: auto;
    left: var(--s-3);
  }
  .people {
    top: var(--s-3);
    right: var(--s-3);
    gap: var(--s-1);
    max-width: 40%;
    overflow: hidden;
  }
  .tool {
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: var(--r-sm);
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tool:hover:not(:disabled) {
    background: var(--n-3);
    color: var(--n-8);
  }
  .tool.on {
    background: var(--primary);
    color: var(--on-primary);
  }
  .tool.on:hover:not(:disabled) {
    background: var(--primary-hover);
    color: var(--on-primary);
  }
  .tool:disabled {
    opacity: 0.35;
    cursor: default;
  }
  .tool.danger:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .swatches {
    display: grid;
    grid-template-columns: repeat(4, 22px);
    gap: var(--s-1);
    padding: 0 var(--s-1);
  }
  .toolbar[data-edge='left'] .swatches,
  .toolbar[data-edge='right'] .swatches {
    grid-template-columns: repeat(2, 22px);
    padding: var(--s-1) 0;
  }
  .swatch {
    width: 22px;
    height: 22px;
    border-radius: var(--r-full);
    background: var(--c);
    border: 2px solid var(--raised);
    box-shadow: 0 0 0 1px var(--line-strong);
    transition: box-shadow var(--fast);
  }
  .swatch:hover {
    box-shadow: 0 0 0 1px var(--n-6);
  }
  .swatch.on {
    box-shadow: 0 0 0 2px var(--n-8);
  }
  .sizes {
    display: flex;
    gap: 2px;
  }
  /* De pie, los tres grosores caben en una fila si son más estrechos. */
  .toolbar[data-edge='left'] .size,
  .toolbar[data-edge='right'] .size {
    width: 22px;
  }
  .dot {
    border-radius: var(--r-full);
    background: currentColor;
  }
  .sep {
    width: 1px;
    height: 20px;
    margin: 0 var(--s-1);
    background: var(--line-strong);
  }
  .zoom {
    min-width: 52px;
    height: 34px;
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
    font-variant-numeric: tabular-nums;
    transition: background var(--fast);
  }
  .zoom:hover {
    background: var(--n-3);
  }
  .person {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: 2px var(--s-2);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    color: var(--n-7);
    white-space: nowrap;
  }
  .person::before {
    content: '';
    width: 8px;
    height: 8px;
    border-radius: var(--r-full);
    background: var(--c);
  }
</style>
