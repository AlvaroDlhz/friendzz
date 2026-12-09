<script lang="ts" module>
  /** Dónde se dejó la vista de cada tablero, para volver al mismo sitio. */
  const cameras = new Map<string, { x: number; y: number; zoom: number }>();
</script>

<script lang="ts">
  import { spell } from '../lib/spell.svelte';
  import { t } from '../lib/i18n.svelte';
  // Tablero infinito del chat abierto. Lo dibujado se guarda en el registro
  // del chat, como los mensajes; los cursores y lo que alguien tiene a medio
  // dibujar viajan aparte y no se guardan.
  import { onMount, tick } from 'svelte';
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
    hit,
    intersects,
    measureText,
    newId,
    onPictureReady,
    parse,
    serialize,
    toPicture,
    type Box,
    type Item,
    type Shape,
    type Tool,
  } from '../lib/board';
  import { avatarColor } from '../lib/format';
  import { app, message as errorText, type BoardEvent } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  const TOOLS: { id: Tool; icon: string; label: () => string; key: string }[] = [
    { id: 'select', icon: 'cursor', label: () => t('Seleccionar'), key: 'V' },
    { id: 'hand', icon: 'hand', label: () => t('Mover la vista'), key: 'H' },
    { id: 'pen', icon: 'pencil', label: () => t('Lápiz'), key: 'P' },
    { id: 'rect', icon: 'square', label: () => t('Rectángulo'), key: 'R' },
    { id: 'ellipse', icon: 'circle', label: () => t('Elipse'), key: 'O' },
    { id: 'line', icon: 'line', label: () => t('Línea'), key: 'L' },
    { id: 'arrow', icon: 'arrow', label: () => t('Flecha'), key: 'A' },
    { id: 'text', icon: 'type', label: () => t('Texto'), key: 'T' },
  ];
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
    try {
      const saved = localStorage.getItem(BAR_KEY) as Edge | null;
      if (saved && EDGES.includes(saved)) return saved;
    } catch {
      // Sin ajustes guardados, arriba.
    }
    return 'top';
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
  let empty = $state(true);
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

  type Gesture =
    | { kind: 'pan'; sx: number; sy: number; cx: number; cy: number }
    | { kind: 'draw'; item: Item; ox: number; oy: number; points: number[] }
    | { kind: 'move'; ox: number; oy: number; originals: Item[]; moved: boolean }
    | { kind: 'marquee'; ox: number; oy: number; box: Box; keep: Set<string> };
  let gesture: Gesture | null = null;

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
      const b = bounds(item);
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
      const box = bounds(shown);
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
    ctx.strokeStyle = '#9fd0ab';
    ctx.setLineDash([]);
    for (const id of selected) {
      const item = items.get(id);
      if (!item) continue;
      const box = bounds(item);
      const pad = item.size / 2 + 5 * px;
      ctx.strokeRect(box.x - pad, box.y - pad, box.w + pad * 2, box.h + pad * 2);
    }
    if (gesture?.kind === 'marquee') {
      const box = gesture.box;
      ctx.fillStyle = 'rgba(159, 208, 171, 0.10)';
      ctx.fillRect(box.x, box.y, box.w, box.h);
      ctx.setLineDash([4 * px, 4 * px]);
      ctx.strokeRect(box.x, box.y, box.w, box.h);
      ctx.setLineDash([]);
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
    c.fillStyle = 'rgba(255, 255, 255, 0.07)';
    for (let x = startX; x < width; x += step) {
      for (let y = startY; y < height; y += step) c.fillRect(x - 0.75, y - 0.75, 1.5, 1.5);
    }
  }

  function paintCursor(c: CanvasRenderingContext2D, x: number, y: number, name: string, tint: string) {
    c.fillStyle = tint;
    c.strokeStyle = '#0d1012';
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
    c.fillStyle = '#0d1012';
    c.fillText(label, x + 18, y + 26.5);
  }

  // ── Cambios ─────────────────────────────────────────────────────────

  function syncFlags() {
    empty = items.size === 0;
    selectedCount = selected.size;
    canUndo = undoStack.length > 0;
    canRedo = redoStack.length > 0;
  }

  /** Aplica aquí y envía al chat un conjunto de cambios: `null` es quitar. */
  async function push(after: Map<string, Item | null>) {
    const puts: Item[] = [];
    const dels: string[] = [];
    for (const [id, item] of after) {
      if (item) {
        items.set(id, item);
        puts.push(item);
      } else {
        items.delete(id);
        selected.delete(id);
        dels.push(id);
      }
    }
    syncFlags();
    invalidate();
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
  }

  /** Un cambio hecho por mí: se aplica y queda apuntado para poder deshacerlo. */
  function commit(after: Map<string, Item | null>) {
    const before = new Map<string, Item | null>();
    for (const id of after.keys()) before.set(id, items.get(id) ?? null);
    undoStack.push({ before, after });
    if (undoStack.length > 200) undoStack.shift();
    redoStack.length = 0;
    void push(after);
  }

  function undo() {
    const change = undoStack.pop();
    if (!change) return;
    redoStack.push(change);
    selected.clear();
    void push(change.before);
  }

  function redo() {
    const change = redoStack.pop();
    if (!change) return;
    undoStack.push(change);
    selected.clear();
    void push(change.after);
  }

  function removeSelected() {
    if (selected.size === 0) return;
    commit(new Map([...selected].map((id) => [id, null])));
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
        } else {
          next.size = STROKES[change.sizeIndex];
        }
      }
      after.set(id, next);
    }
    if (after.size) commit(after);
  }

  function onRemote(entries: BoardEntry[]) {
    for (const entry of entries) {
      const item = entry.deleted ? null : parse(entry.id, entry.data);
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
    if (previous && previous.text === item.text && previous.size === item.size && previous.color === item.color) {
      return;
    }
    commit(new Map([[item.id, item]]));
  }

  // ── Ratón ───────────────────────────────────────────────────────────

  function pick(x: number, y: number): Item | null {
    const tolerance = 6 / camera.zoom;
    const stack = ordered();
    for (let i = stack.length - 1; i >= 0; i--) {
      if (hit(stack[i], x, y, tolerance)) return stack[i];
    }
    return null;
  }

  function updateCursor() {
    if (gesture?.kind === 'pan') cursorStyle = 'grabbing';
    else if (tool === 'hand' || spaceHeld) cursorStyle = 'grab';
    else if (tool === 'select') cursorStyle = gesture?.kind === 'move' ? 'move' : 'default';
    else if (tool === 'text') cursorStyle = 'text';
    else cursorStyle = 'crosshair';
  }

  function onPointerDown(e: PointerEvent) {
    if (!canvas || gesture) return;
    if (editing) {
      finishText();
      return;
    }
    const { sx, sy } = local(e);
    const at = toWorld(sx, sy);
    canvas.setPointerCapture(e.pointerId);

    if (e.button === 1 || e.button === 2 || tool === 'hand' || spaceHeld) {
      gesture = { kind: 'pan', sx, sy, cx: camera.x, cy: camera.y };
    } else if (e.button !== 0) {
      return;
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
    const at = toWorld(sx, sy);
    pointer = at;
    const g = gesture;
    if (g?.kind === 'pan') {
      camera.x = g.cx + (sx - g.sx);
      camera.y = g.cy + (sy - g.sy);
      pointer = toWorld(sx, sy);
      placeEditor();
    } else if (g?.kind === 'draw') {
      const item = g.item;
      if (item.t === 'pen') {
        const n = g.points.length;
        // Se salta lo que apenas se mueve: menos puntos y trazo más limpio.
        if (Math.hypot(at.x - g.points[n - 2], at.y - g.points[n - 1]) >= 1.5 / camera.zoom && n < 8000) {
          g.points.push(at.x, at.y);
          layoutPen(item, g.points);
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
      if (!g.moved && Math.hypot(dx, dy) * camera.zoom < 3) return;
      g.moved = true;
      for (const original of g.originals) {
        items.set(original.id, { ...original, x: original.x + dx, y: original.y + dy });
      }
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
        if (intersects(bounds(item), g.box)) selected.add(item.id);
      }
      selectedCount = selected.size;
    }
    if (g) invalidate();
    live();
  }

  function layoutPen(item: Item, points: number[]) {
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (let i = 0; i < points.length; i += 2) {
      minX = Math.min(minX, points[i]);
      maxX = Math.max(maxX, points[i]);
      minY = Math.min(minY, points[i + 1]);
      maxY = Math.max(maxY, points[i + 1]);
    }
    item.x = minX;
    item.y = minY;
    item.w = maxX - minX;
    item.h = maxY - minY;
    item.pts = points.map((n, i) => n - (i % 2 ? minY : minX));
  }

  /** Con Mayús, las líneas van en ángulos de 15 grados. */
  function snapAngle(item: Item) {
    const length = Math.hypot(item.w, item.h);
    const step = Math.PI / 12;
    const angle = Math.round(Math.atan2(item.h, item.w) / step) * step;
    item.w = Math.cos(angle) * length;
    item.h = Math.sin(angle) * length;
  }

  function onPointerUp(e: PointerEvent) {
    const g = gesture;
    if (!g) return;
    gesture = null;
    if (canvas?.hasPointerCapture(e.pointerId)) canvas.releasePointerCapture(e.pointerId);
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
    } else if (g.kind === 'move' && g.moved) {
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
      void push(after);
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

  function typing(e: KeyboardEvent): boolean {
    const el = e.target as HTMLElement | null;
    return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
  }

  function onKeyDown(e: KeyboardEvent) {
    if (app.dialog || typing(e)) return;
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
    } else if (mod) {
      return;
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
    }
    updateCursor();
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
    const el = e.target as HTMLElement | null;
    const writing =
      !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
    if (app.dialog || writing) return;
    const pasted = Array.from(e.clipboardData?.files ?? []);
    if (!pasted.some((file) => file.type.startsWith('image/'))) return;
    e.preventDefault();
    void addImages(pasted, pointer ?? undefined);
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
    updateCursor();
  }

  // ── Vida del tablero ────────────────────────────────────────────────

  onMount(() => {
    ctx = canvas!.getContext('2d');
    onPictureReady(invalidate);
    font = getComputedStyle(document.body).fontFamily || 'sans-serif';

    const resize = new ResizeObserver(() => {
      if (!canvas || !host) return;
      const ratio = window.devicePixelRatio || 1;
      width = host.clientWidth;
      height = host.clientHeight;
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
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

<svelte:window onkeydown={onKeyDown} onkeyup={onKeyUp} onpaste={onPaste} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="board"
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
    style:cursor={cursorStyle}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onpointerleave={() => {
      if (gesture) return;
      pointer = null;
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
    <div class="center"><span class="spinner"></span></div>
  {:else if empty && !editing}
    <div class="center">
      <p class="lead">{t('El tablero está vacío')}</p>
      <p class="hint">
        {t('Elige una herramienta y dibuja. Todos los de este chat ven lo mismo, al momento.')}
      </p>
    </div>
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
    <span class="rule"></span>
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
    <span class="rule"></span>
    <div class="sizes" role="group" aria-label={t('Grosor')}>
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
    {#if selectedCount > 0}
      <span class="rule"></span>
      <button class="tool danger" onclick={removeSelected} title={t('Eliminar (Supr)')} aria-label={t('Eliminar')}>
        <Icon name="trash" size={18} />
      </button>
    {/if}
  </div>

  <div class="corner">
    <button class="tool" onclick={undo} disabled={!canUndo} title={t('Deshacer (Ctrl+Z)')} aria-label={t('Deshacer')}>
      <Icon name="undo" size={18} />
    </button>
    <button
      class="tool"
      onclick={redo}
      disabled={!canRedo}
      title={t('Rehacer (Ctrl+Mayús+Z)')}
      aria-label={t('Rehacer')}
    >
      <Icon name="redo" size={18} />
    </button>
    <span class="sep"></span>
    <button class="tool" onclick={() => zoomBy(1 / 1.25)} title={t('Alejar')} aria-label={t('Alejar')}>
      <Icon name="minus" size={18} />
    </button>
    <button class="zoom" onclick={fit} title={t('Encuadrar todo')}>{zoomShown}%</button>
    <button class="tool" onclick={() => zoomBy(1.25)} title={t('Acercar')} aria-label={t('Acercar')}>
      <Icon name="plus" size={18} />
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
    background: var(--n-1);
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
    color: var(--n-5);
  }
  .center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    padding: var(--s-6);
    text-align: center;
    pointer-events: none;
  }
  .lead {
    margin: 0;
    font-size: var(--t-md);
    font-weight: 600;
    color: var(--n-7);
  }
  .center .hint {
    margin: 0;
    max-width: 40ch;
    font-size: var(--t-sm);
  }
  .toolbar,
  .corner,
  .people {
    position: absolute;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: var(--s-1);
    background: var(--n-2);
    border: 1px solid var(--n-4);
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
    background: var(--n-4);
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
    background: var(--accent);
    color: var(--on-accent);
  }
  .tool.on:hover:not(:disabled) {
    background: var(--accent-hover);
    color: var(--on-accent);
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
    border: 2px solid var(--n-2);
    box-shadow: 0 0 0 1px var(--n-4);
    transition: box-shadow var(--fast);
  }
  .swatch:hover {
    box-shadow: 0 0 0 1px var(--n-6);
  }
  .swatch.on {
    box-shadow: 0 0 0 2px var(--accent);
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
    background: var(--n-4);
  }
  .zoom {
    min-width: 52px;
    height: 34px;
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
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
    font-weight: 600;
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
