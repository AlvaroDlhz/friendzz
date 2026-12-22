// La entrada de la app cuando el motor ya ha arrancado: un esqueleto de la
// pantalla hecho de cuadraditos, todos en la misma cuadrícula y con las esquinas
// de su componente. Cada pieza llega a su silueta subiendo unos píxeles y sale de
// un gris casi negro hasta tomar su color. Dentro de cada panel entran en
// cascada, de arriba abajo; los paneles, todos a la vez.
//
// Las siluetas no se dibujan a mano: se mide la pantalla, que ya está montada
// bajo el telón (ver `measure`), y se le saca una foto (ver `picture`). Así vale
// para cualquier vista y tamaño. Nada sale del navegador.
//
// Es un adorno y no hace esperar a nadie: debajo, la app ya recibe el ratón, el
// teclado y el foco, y los lectores de pantalla la leen. Pulsar, girar la rueda o
// tocar una tecla quita la animación y hace además lo que haría siempre.

import { tablet } from './tablet.svelte';

/** Todo en segundos. Aquí se ajusta el ritmo. */
const TIMING = {
  /** Lo que tarda el esqueleto en aparecer. */
  rise: 0.27,
  /** Cuándo empiezan a llegar las piezas. */
  open: 0.37,
  /** Lo que tarda cada una, y lo que espera la última de cada panel. */
  piece: 0.86,
  cascade: 0.27,
};
const END = TIMING.open + TIMING.cascade + TIMING.piece;
/** Lo que dura el relevo entre el último cuadro y la página de verdad. */
const HANDOVER = 0.1;
/** Lo que puede tardar la preparación, en milisegundos. Si no llega, no hay animación. */
const LIMIT = 900;
/** De ese tiempo, lo que se espera a las fotos que aún se están cargando. */
const IMAGES = 200;
/** Lo que trabaja seguido sin dejar pasar una tecla o un clic. */
const SLICE = 16;
/** Lo que sube cada pieza al llegar, en píxeles. */
const LIFT = 12;
/** Lado de cada cuadrado, en píxeles. */
const CELL = 2;

type Color = [number, number, number];
interface Box {
  x: number;
  y: number;
  r: number;
  b: number;
}
/** Los radios de una caja: arriba izquierda y derecha, abajo derecha e izquierda. */
type Radii = [number, number, number, number];
interface Shape {
  /** La caja completa, aunque se vea solo una parte. */
  box: Box;
  radii: Radii;
}
interface Grid {
  cell: number;
  cols: number;
  rows: number;
  /** Dónde empieza, en píxeles reales. */
  x: number;
  y: number;
}

/** Suelta el turno si ya lleva mucho seguido, y se corta si la entrada ya no hace falta. */
interface Rest {
  due(): boolean;
  take(): Promise<void>;
}

const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

const VERTEX = `
  attribute vec2 a;
  void main() { gl_Position = vec4(a, 0.0, 1.0); }`;

const MOSAIC = `
  precision highp float;
  uniform vec2 grid;
  uniform vec2 size;
  uniform vec2 corner;
  uniform float cell;
  uniform float t;
  uniform vec3 back;
  uniform float lift;        // lo que sube cada pieza, en píxeles reales
  uniform vec3 grain1;
  uniform vec3 grain2;
  uniform vec3 grain3;
  uniform sampler2D map;     // por cuadrado: color del panel, y turno de la pieza
  uniform sampler2D centers; // por cuadrado: el centro de su pieza
  uniform sampler2D page;    // la foto de la pantalla

  float hash(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
  }
  float smoothed(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + 1.0), f.x), f.y);
  }

  // Trama ordenada de 4 × 4: a cada cuadrado le toca encenderse a un nivel.
  float dither(vec2 c) {
    vec2 a = mod(c, 2.0), b = mod(floor(c / 2.0), 2.0);
    float fine = mod(2.0 * a.x + 3.0 * a.y, 4.0), coarse = mod(2.0 * b.x + 3.0 * b.y, 4.0);
    return (4.0 * fine + coarse + 0.5) / 16.0;
  }

  vec2 at(vec2 p) { return (floor((p - corner) / cell) + 0.5) / grid; }
  // En cuadrados; cada coordenada va repartida en dos canales. Los cuatro bits
  // altos del primero dicen cuánto del cuadrado cae dentro de la esquina redonda.
  vec2 center(vec2 p) {
    vec4 c = floor(texture2D(centers, at(p)) * 255.0 + 0.5);
    return vec2(mod(c.x, 16.0), c.z) * 256.0 + c.yw;
  }
  float covers(vec2 p) { return floor(floor(texture2D(centers, at(p)).r * 255.0 + 0.5) / 16.0) / 15.0; }

  // El cuarto canal lleva dos cosas: el turno (de 1 a 127, 0 si no hay pieza) y,
  // en el último bit, si el cuadrado se dibuja en la silueta.
  float turnOf(float a) { return floor(a * 127.5 + 0.01); }
  float drawnOf(float a) { return mod(floor(a * 255.0 + 0.5), 2.0); }

  // Lo que espera ese turno, de 0 a 1, y por dónde va.
  float waits(float turn) { return max(0.0, turn - 1.0) / 126.0; }
  float progress(float turn) {
    return clamp((t - ${TIMING.open.toFixed(2)} - waits(turn) * ${TIMING.cascade.toFixed(2)}) / ${TIMING.piece.toFixed(2)}, 0.0, 1.0);
  }

  void main() {
    vec2 p = vec2(gl_FragCoord.x, size.y - gl_FragCoord.y);
    vec4 here = texture2D(map, at(p));

    // Un reflejo que fluye despacio, y el gris que le toca a cada sitio.
    vec2 q = p / size.y;
    float flow = smoothed(q * 3.2 + vec2(t * 0.9, -t * 0.5)) * 0.65 + smoothed(q * 7.0 - vec2(t * 0.7, t * 0.4)) * 0.35;
    float hue = smoothed(q * 1.7 + 5.0 + t * 0.35);
    vec3 grain = mix(mix(grain1, grain2, smoothstep(0.2, 0.55, hue)), grain3, smoothstep(0.6, 0.85, hue));

    // Debajo, los paneles con sus bordes; donde hay pieza, el panel liso.
    float turnHere = turnOf(here.a);
    vec3 color = mix(texture2D(page, p / size).rgb, here.rgb, step(0.5, turnHere));

    // La silueta: cuadrados que se encienden de arriba abajo y que se apagan por
    // orden de trama cuando llega la pieza.
    float level = dither(floor((p - corner) / cell));
    float lit = smoothstep(level - 0.2, level + 0.2, flow * 1.25 - 0.1);
    float born = smoothstep(0.0, 0.16, t - 0.14 * waits(turnHere));
    float left = 1.0 - smoothstep(level * 0.22, level * 0.22 + 0.2, progress(turnHere));
    color = mix(color, grain, drawnOf(here.a) * covers(p) * left * born * (0.45 + 0.55 * lit));

    // La pieza, que viene de abajo: se busca cuál cae aquí ahora mismo.
    for (int i = 0; i < 3; i++) {
      vec2 look = p - vec2(0.0, lift * 0.5 * float(i));
      float turn = turnOf(texture2D(map, at(look)).a);
      if (turn < 0.5) continue;
      float u = progress(turn);
      vec2 from = p - vec2(0.0, lift * pow(1.0 - u, 5.0));
      vec4 own = texture2D(map, at(from));
      if (turnOf(own.a) < 0.5 || distance(center(from), center(look)) > 0.5) continue;
      vec3 piece = texture2D(page, from / size).rgb;
      // Lo que destaca del panel sale del gris de la silueta y toma su color.
      float stands = clamp(distance(piece, own.rgb) * 1.6, 0.0, 1.0);
      piece = mix(mix(own.rgb, grain, stands), piece, smoothstep(0.12, 0.8, u));
      color = mix(color, piece, smoothstep(level * 0.16, level * 0.16 + 0.24, u));
      break;
    }

    gl_FragColor = vec4(mix(back, color, smoothstep(0.0, ${TIMING.rise.toFixed(2)}, t)), 1.0);
  }`;

/** Lee cualquier color de CSS como tres números de 0 a 1. */
function readColor(css: string): Color {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 1;
  const pen = canvas.getContext('2d')!;
  pen.fillStyle = css;
  pen.fillRect(0, 0, 1, 1);
  const [r, g, b] = pen.getImageData(0, 0, 1, 1).data;
  return [r / 255, g / 255, b / 255];
}

const toBox = (r: DOMRect): Box => ({ x: r.left, y: r.top, r: r.right, b: r.bottom });

function overlap(a: Box, b: Box): Box | null {
  const c = { x: Math.max(a.x, b.x), y: Math.max(a.y, b.y), r: Math.min(a.r, b.r), b: Math.min(a.b, b.b) };
  return c.r > c.x && c.b > c.y ? c : null;
}

function radiiOf(el: Element, z: Box): Radii {
  const s = getComputedStyle(el);
  const [w, h] = [z.r - z.x, z.b - z.y];
  const corners = [s.borderTopLeftRadius, s.borderTopRightRadius, s.borderBottomRightRadius, s.borderBottomLeftRadius];
  const radii = corners.map(
    (v) => (v.includes('%') ? (parseFloat(v) / 100) * Math.min(w, h) : parseFloat(v)) || 0,
  ) as Radii;
  // Como hace CSS: si dos esquinas no caben en un lado, encogen todas.
  const [a, b, c, d] = radii;
  const fits = Math.min(1, w / (a + b || 1), w / (c + d || 1), h / (b + c || 1), h / (d + a || 1));
  return radii.map((v) => v * fits) as Radii;
}

/** La forma de un elemento, con las esquinas que de verdad enseña. */
function shapeOf(el: Element): Shape {
  const box = toBox(el.getBoundingClientRect());
  const same = (z: Box) =>
    Math.max(Math.abs(z.x - box.x), Math.abs(z.y - box.y), Math.abs(z.r - box.r), Math.abs(z.b - box.b)) <= 2;
  // Lo que llena a su padre (una foto en su marco) toma las esquinas de él.
  for (let e: Element | null = el; e; e = e.parentElement) {
    const z = toBox(e.getBoundingClientRect());
    if (!same(z)) break;
    const radii = radiiOf(e, z);
    if (radii.some(Boolean)) return { box, radii };
  }
  // Un icono suelto, o el campo de dentro de un buscador, no tiene esquinas
  // propias: se le redondean un poco.
  const radius = el.matches('svg, input') ? Math.min(4, (box.b - box.y) / 2) : 0;
  return { box, radii: [radius, radius, radius, radius] };
}

/**
 * Mide la pantalla y la pasa a la cuadrícula: de qué color es el panel que hay
 * en cada cuadrado y, si es parte de una pieza, en qué turno entra y si se
 * dibuja en la silueta (ver `turnOf` en el mosaico).
 */
async function measure(
  root: HTMLElement,
  density: number,
  g: Grid,
  rest: Rest,
): Promise<{ map: Uint8Array; centers: Uint8Array }> {
  const canvas = document.createElement('canvas');
  canvas.width = g.cols;
  canvas.height = g.rows;
  const pen = canvas.getContext('2d', { willReadFrequently: true })!;
  const pieces = new Uint8Array(g.cols * g.rows);
  const centers = new Uint8Array(g.cols * g.rows * 4);

  /** La caja en cuadrados enteros, de uno por lo menos. */
  function snap(z: Box): Box {
    const x = Math.round((z.x * density - g.x) / g.cell);
    const y = Math.round((z.y * density - g.y) / g.cell);
    const r = Math.max(x + 1, Math.round((z.r * density - g.x) / g.cell));
    const b = Math.max(y + 1, Math.round((z.b * density - g.y) / g.cell));
    return { x, y, r, b };
  }
  const inCells = (radii: Radii) => radii.map((v) => (v * density) / g.cell) as Radii;

  function panel(z: Box, color: string, radii: Radii) {
    const { x, y, r, b } = snap(z);
    pen.fillStyle = color;
    pen.beginPath();
    pen.roundRect(x, y, r - x, b - y, inCells(radii));
    pen.fill();
  }

  /**
   * Una pieza: su silueta (`visible`), y todo lo que ocupa de verdad (`whole`:
   * letras altas, bordes, sombras), que va tapado hasta que llega.
   */
  function mark(visible: Box, shape: Shape, whole: Box, frame: Box) {
    // Lo que está a la misma altura del panel entra junto.
    const height = ((whole.y + whole.b) / 2 - frame.y) / (frame.b - frame.y);
    const turn = 1 + Math.round(126 * Math.min(1, Math.max(0, height)));
    const e = snap(whole);
    const [cx, cy] = [Math.round((e.x + e.r) / 2), Math.round((e.y + e.b) / 2)].map((v) => Math.max(0, v));
    const f = snap(shape.box);
    const [tl, tr, br, bl] = inCells(shape.radii);
    /** Cuánto de ese cuadrado cae dentro de la forma, de 0 a 1. */
    const inside = (x: number, y: number) => {
      const [onLeft, onTop] = [x < (f.x + f.r) / 2, y < (f.y + f.b) / 2];
      const radius = onTop ? (onLeft ? tl : tr) : onLeft ? bl : br;
      const dx = radius - (onLeft ? x - f.x : f.r - x);
      const dy = radius - (onTop ? y - f.y : f.b - y);
      return dx > 0 && dy > 0 ? Math.min(1, Math.max(0, radius + 0.5 - Math.hypot(dx, dy))) : 1;
    };
    const fill = (z: Box, drawn: boolean) => {
      const { x, y, r, b } = snap(z);
      for (let j = Math.max(0, y); j < Math.min(g.rows, b); j++) {
        for (let i = Math.max(0, x); i < Math.min(g.cols, r); i++) {
          const k = j * g.cols + i;
          let covered = drawn ? Math.round(15 * inside(i + 0.5, j + 0.5)) : 0;
          if (drawn ? !covered : pieces[k]) continue;
          // Si otra pieza ya llegaba hasta aquí, la esquina no le hace mella.
          if (pieces[k] & 1) covered = Math.max(covered, centers[k * 4] >> 4);
          pieces[k] = 2 * turn + (drawn ? 1 : 0);
          centers[k * 4] = (covered << 4) | (cx >> 8);
          centers[k * 4 + 1] = cx & 255;
          centers[k * 4 + 2] = cy >> 8;
          centers[k * 4 + 3] = cy & 255;
        }
      }
    };
    fill({ x: whole.x - 3, y: whole.y - 3, r: whole.r + 3, b: whole.b + 3 }, false);
    fill(visible, true);
  }

  async function walk(el: Element, view: Box, frame: Box) {
    if (rest.due()) await rest.take();
    const s = getComputedStyle(el);
    if (s.display === 'none' || s.visibility === 'hidden' || s.clipPath !== 'none') return;
    // Lo que aún está apareciendo cuenta: en la foto ya sale entero.
    if (s.opacity === '0' && !el.getAnimations().length) return;
    const z = overlap(toBox(el.getBoundingClientRect()), view);
    const plain = /^rgba\(.*, 0\)$|^transparent$/.test(s.backgroundColor) && s.backgroundImage === 'none';
    const small = !!z && z.r - z.x < 64 && z.b - z.y < 64;
    // Los dibujos, los controles con cuerpo y lo que tiene color propio y nada más
    // dentro, o es pequeño (avatares, contadores), son siluetas de una pieza.
    if (
      el.matches('svg, img, video, canvas, input') ||
      (!plain && (small || !el.childElementCount || el.matches('button, textarea, select')))
    ) {
      if (z) mark(z, shapeOf(el), z, frame);
      return;
    }
    if (z && !plain) {
      panel(z, s.backgroundColor, radiiOf(el, z));
      if (z.b - z.y > 160) frame = z;
    }
    const inner = /auto|scroll|hidden|clip/.test(s.overflowX + s.overflowY) ? z : view;
    if (!inner) return;
    for (const child of el.childNodes) {
      if (child instanceof Element) await walk(child, inner, frame);
      else if (child.nodeType === Node.TEXT_NODE && child.textContent?.trim()) {
        const range = document.createRange();
        range.selectNodeContents(child);
        for (const r of range.getClientRects()) {
          // Una barra por renglón, a la altura de las letras.
          const gap = r.height * 0.22;
          const letters = { x: r.left, y: r.top + gap, r: r.right, b: r.bottom - gap };
          const radius = Math.min(4, (letters.b - letters.y) / 2);
          const bar = overlap(letters, inner);
          const line = overlap(toBox(r), inner);
          if (bar && line) mark(bar, { box: letters, radii: [radius, radius, radius, radius] }, line, frame);
        }
      }
    }
  }

  const all = { x: 0, y: 0, r: innerWidth, b: innerHeight };
  pen.fillStyle = getComputedStyle(document.body).backgroundColor;
  pen.fillRect(0, 0, g.cols, g.rows);
  await walk(root, all, all);

  const map = new Uint8Array(pen.getImageData(0, 0, g.cols, g.rows).data);
  pieces.forEach((piece, i) => (map[i * 4 + 3] = piece));
  return { map, centers };
}

/** Las reglas que valen ahora mismo, con las de `@media` ya resueltas. */
function* activeRules(rules: CSSRuleList): Generator<string> {
  for (const rule of rules) {
    if (!(rule instanceof CSSMediaRule)) yield rule.cssText;
    // Dentro de una imagen, el navegador no sabe si hay ratón o dedo.
    else if (matchMedia(rule.conditionText).matches) yield* activeRules(rule.cssRules);
  }
}

/** Una foto o un fotograma, del tamaño al que se ve. Vacío si aún no ha cargado. */
function snapshot(el: HTMLImageElement | HTMLVideoElement | HTMLCanvasElement, density: number): string {
  const [w, h] =
    el instanceof HTMLImageElement
      ? [el.naturalWidth, el.naturalHeight]
      : el instanceof HTMLVideoElement
        ? [el.videoWidth, el.videoHeight]
        : [el.width, el.height];
  const { left, top, right, bottom, width, height } = el.getBoundingClientRect();
  if (!w || !h || !width || !height) return '';
  // Lo que queda fuera de la ventana no sale en la foto.
  if (right < 0 || bottom < 0 || left > innerWidth || top > innerHeight) return '';
  // Las que ya vienen dentro de la página se usan tal cual: codificarlas otra
  // vez es lo que más tarda de toda la preparación.
  if (el instanceof HTMLImageElement && el.src.startsWith('data:') && el.src.length < 200_000) return el.src;
  // Sin pasar de lo que se ve: una foto grande tardaría en copiarse.
  const scale = Math.min(1, (Math.max(width / w, height / h) || 1) * density);
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(w * scale));
  canvas.height = Math.max(1, Math.round(h * scale));
  try {
    // Se lee enseguida: sin pasar por la tarjeta gráfica, que obligaría a esperarla.
    canvas.getContext('2d', { willReadFrequently: true })!.drawImage(el, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL('image/webp', 0.92);
  } catch {
    return '';
  }
}

/**
 * Una foto de la pantalla: se copia dentro de un SVG, que el navegador sabe
 * dibujar como imagen. El `<svg>` hace de `:root`, así que los tokens valen igual.
 */
async function picture(root: HTMLElement, density: number, rest: Rest): Promise<HTMLCanvasElement> {
  const copy = root.cloneNode(true) as HTMLElement;
  const from = [...root.querySelectorAll<HTMLElement>('*')];
  const to = [...copy.querySelectorAll<HTMLElement>('*')];
  for (const [i, el] of from.entries()) {
    if (rest.due()) await rest.take();
    const twin = to[i];
    // Lo que está puesto en los controles no viaja con la copia.
    if (el instanceof HTMLInputElement) {
      twin.setAttribute('value', el.value);
      twin.toggleAttribute('checked', el.checked);
    } else if (el instanceof HTMLTextAreaElement) {
      twin.textContent = el.value;
    } else if (el instanceof HTMLImageElement || el instanceof HTMLVideoElement || el instanceof HTMLCanvasElement) {
      // Una imagen dentro de otra no puede pedir archivos: van metidos en ella.
      const still = document.createElement('img');
      for (const { name, value } of el.attributes) {
        if (!/^(src|srcset|loading|poster)$/.test(name)) still.setAttribute(name, value);
      }
      const s = getComputedStyle(el);
      still.style.width = s.width;
      still.style.height = s.height;
      still.style.objectFit = s.objectFit;
      const src = snapshot(el, density);
      if (src) still.src = src;
      else still.style.visibility = 'hidden';
      twin.replaceWith(still);
      continue;
    }
    const s = getComputedStyle(el);
    // Las que ya se movían (una ruedita, un aviso) se quedan como están.
    twin.style.animation = 'none';
    if (/auto|scroll/.test(s.overflowY) && el.scrollHeight > el.clientHeight) {
      // La barra de desplazamiento no mide igual en una imagen: se deja su sitio.
      const bar = el.offsetWidth - el.clientWidth - parseFloat(s.borderLeftWidth) - parseFloat(s.borderRightWidth);
      twin.style.overflow = 'hidden';
      twin.style.paddingRight = `${parseFloat(s.paddingRight) + bar}px`;
    }
    // Ni lo que se ha desplazado: se sube el contenido otro tanto.
    const first = el.scrollTop ? el.firstElementChild : null;
    if (!first) continue;
    const margin = parseFloat(getComputedStyle(first).marginTop) || 0;
    (twin.firstElementChild as HTMLElement).style.marginTop = `${margin - el.scrollTop}px`;
  }
  await rest.take();

  const body = document.createElement('body');
  body.append(copy);
  const sheet = document.createElement('style');
  sheet.textContent = [...document.styleSheets].flatMap((s) => [...activeRules(s.cssRules)]).join('\n');

  const SVG = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(SVG, 'svg');
  // En la foto, `:root` es ella: sin las marcas de la página (`data-tablet`…)
  // una tableta saldría con la distribución de escritorio.
  const page = document.documentElement;
  for (const { name, value } of page.attributes) svg.setAttribute(name, value);
  svg.setAttribute('width', `${innerWidth}`);
  svg.setAttribute('height', `${innerHeight}`);
  // Tampoco sabe lo que ocupan los bordes redondeados de la pantalla.
  const vars = getComputedStyle(page);
  for (const name of ['--safe-t', '--safe-r', '--safe-b', '--safe-l']) {
    const value = vars.getPropertyValue(name);
    if (value) svg.style.setProperty(name, value);
  }
  const holder = document.createElementNS(SVG, 'foreignObject');
  const { x, y, width, height } = root.getBoundingClientRect();
  for (const [name, value] of Object.entries({ x, y, width, height })) holder.setAttribute(name, `${value}`);
  holder.append(sheet, body);
  svg.append(holder);

  const image = new Image();
  // Un nombre o un mensaje puede traer caracteres que el XML no admite.
  const xml = new XMLSerializer().serializeToString(svg).replace(/[\0-\x08\x0b\x0c\x0e-\x1f\ufffe\uffff]|\p{Cs}/gu, '');
  image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`;
  await image.decode();
  const canvas = document.createElement('canvas');
  canvas.width = innerWidth * density;
  canvas.height = innerHeight * density;
  const pen = canvas.getContext('2d')!;
  pen.fillStyle = getComputedStyle(document.body).backgroundColor;
  pen.fillRect(0, 0, canvas.width, canvas.height);
  pen.scale(density, density);
  pen.drawImage(image, 0, 0);
  return canvas;
}

function program(gl: WebGLRenderingContext): WebGLProgram {
  const p = gl.createProgram();
  for (const [kind, code] of [
    [gl.VERTEX_SHADER, VERTEX],
    [gl.FRAGMENT_SHADER, MOSAIC],
  ] as const) {
    const shader = gl.createShader(kind)!;
    gl.shaderSource(shader, code);
    gl.compileShader(shader);
    gl.attachShader(p, shader);
  }
  gl.linkProgram(p);
  return p;
}

/** Se mira al ir a usarlo: preguntar antes obliga a esperar a que compile. */
function check(gl: WebGLRenderingContext, p: WebGLProgram) {
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
    const logs = (gl.getAttachedShaders(p) ?? []).map((s) => gl.getShaderInfoLog(s));
    throw new Error([gl.getProgramInfoLog(p), ...logs].join('\n'));
  }
}

/** Las fotos que ya se están cargando, sin esperar más de un momento. */
function imagesReady(root: HTMLElement): Promise<unknown> {
  const pending = [...root.querySelectorAll('img')].filter((img) => !img.complete && img.loading !== 'lazy');
  const loaded = Promise.all(pending.map((img) => img.decode().catch(() => {})));
  return Promise.race([loaded, new Promise((done) => setTimeout(done, IMAGES))]);
}

/** Una vez por carga: volver a montar la app no es volver a entrar. */
let played = false;

/** Para la raíz de la app: entra con su esqueleto la primera vez que se monta. */
export function enters(node: HTMLElement) {
  if (played) return;
  played = true;
  // En segundo plano no avanza ninguna animación: se vería al volver, tarde.
  if (reduced() || document.hidden) return;
  // En teléfono, de momento, se abre directa: el último cuadro no coincide aún
  // con la app y daría un salto.
  if (tablet.phone) return;
  // La ventana entera, con las franjas de aviso que haya encima de la app.
  const root = node.closest<HTMLElement>('.frame') ?? node;

  const curtain = document.createElement('canvas');
  curtain.setAttribute('aria-hidden', 'true');
  Object.assign(curtain.style, {
    position: 'fixed',
    inset: '0',
    width: '100%',
    height: '100%',
    // Por debajo de los avisos: un error no puede esperar a que acabe.
    zIndex: '9',
    background: 'var(--canvas)',
    // Lo que se pulse llega a la app, no al telón.
    pointerEvents: 'none',
  });
  document.body.append(curtain);

  let gl: WebGLRenderingContext | null = null;
  let frame = 0;
  let timer = 0;
  const over = new AbortController();
  const finish = () => {
    if (over.signal.aborted) return;
    over.abort();
    cancelAnimationFrame(frame);
    clearTimeout(timer);
    curtain.remove();
    root.style.removeProperty('opacity');
    gl?.getExtension('WEBGL_lose_context')?.loseContext();
    // Sin esperar a que el navegador recoja la memoria.
    curtain.width = curtain.height = 0;
  };
  for (const kind of ['pointerdown', 'keydown', 'wheel', 'resize']) {
    addEventListener(kind, finish, { signal: over.signal, capture: true, passive: true });
  }
  document.addEventListener('visibilitychange', finish, { signal: over.signal });
  timer = window.setTimeout(finish, LIMIT);
  const deadline = performance.now() + LIMIT;
  /** Un trabajo seguido retrasa el temporizador: se mira también al acabarlo. */
  const late = () => {
    if (performance.now() > deadline) finish();
    return over.signal.aborted;
  };
  let since = performance.now();
  const rest: Rest = {
    due: () => performance.now() - since > SLICE,
    async take() {
      await new Promise((done) => setTimeout(done));
      if (late()) throw new Error('ya no hace falta');
      since = performance.now();
    },
  };

  void (async () => {
    try {
      // Dibujado sin tarjeta gráfica iría a tirones: mejor sin animación.
      gl = curtain.getContext('webgl', { alpha: false, antialias: false, failIfMajorPerformanceCaveat: true });
      // Sin soltar el turno antes: no puede verse ni un telón vacío.
      if (!gl) return finish();
      curtain.addEventListener('webglcontextlost', finish, { signal: over.signal });
      await rest.take();
      // Compila mientras se hace la foto.
      const shader = program(gl);
      await imagesReady(root);
      if (late()) return;
      const density = Math.min(devicePixelRatio, 1.5);
      const page = await picture(root, density, rest);
      await rest.take();
      const step = await prepare(gl, shader, page, density);
      // Ya está en la tarjeta gráfica.
      page.width = page.height = 0;
      if (late()) return;
      clearTimeout(timer);
      // Si el navegador deja de pintar a medias, la app no se queda tapada.
      timer = window.setTimeout(finish, END * 1000 + 500);
      play(step);
    } catch (e) {
      // Se quitó mientras se preparaba: no es un fallo.
      if (over.signal.aborted) return;
      // Si falla, la app tiene que verse igual.
      console.error('entrada:', e);
      finish();
    }
  })();

  return { destroy: finish };

  function play(draw: (t: number) => void) {
    // Transparente y no oculta: así conserva el foco y la leen los lectores.
    root.style.opacity = '0';
    let start = 0;
    const step = (now: number) => {
      start ||= now;
      const t = (now - start) / 1000;
      if (t >= END) return finish();
      draw(t);
      // Al final vuelve la página de verdad y el telón se desvanece sobre ella:
      // si algo cambió mientras tanto, no se nota un salto.
      const left = (END - t) / HANDOVER;
      if (left < 1) {
        root.style.removeProperty('opacity');
        curtain.style.opacity = `${left}`;
      }
      frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  }

  /** Lo sube todo a la tarjeta gráfica y devuelve cómo dibujar cada instante. */
  async function prepare(
    gl: WebGLRenderingContext,
    p: WebGLProgram,
    page: HTMLCanvasElement,
    density: number,
  ): Promise<(t: number) => void> {
    curtain.width = innerWidth * density;
    curtain.height = innerHeight * density;
    gl.viewport(0, 0, curtain.width, curtain.height);

    const cell = Math.round(CELL * density);
    const cols = Math.ceil(curtain.width / cell);
    const rows = Math.ceil(curtain.height / cell);
    const grid: Grid = {
      cell,
      cols,
      rows,
      x: Math.floor((curtain.width - cols * cell) / 2),
      y: Math.floor((curtain.height - rows * cell) / 2),
    };

    check(gl, p);
    gl.useProgram(p);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const a = gl.getAttribLocation(p, 'a');
    gl.enableVertexAttribArray(a);
    gl.vertexAttribPointer(a, 2, gl.FLOAT, false, 0, 0);

    const texture = (slot: number, filter: number) => {
      gl.activeTexture(gl.TEXTURE0 + slot);
      gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
      for (const which of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, which, filter);
      for (const which of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, which, gl.CLAMP_TO_EDGE);
    };
    const { map, centers } = await measure(root, density, grid, rest);
    await rest.take();
    texture(0, gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, cols, rows, 0, gl.RGBA, gl.UNSIGNED_BYTE, map);
    texture(1, gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, cols, rows, 0, gl.RGBA, gl.UNSIGNED_BYTE, centers);
    texture(2, gl.LINEAR);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, page);

    const uniform = (name: string) => gl.getUniformLocation(p, name);
    gl.uniform1i(uniform('map'), 0);
    gl.uniform1i(uniform('centers'), 1);
    gl.uniform1i(uniform('page'), 2);
    gl.uniform2f(uniform('grid'), cols, rows);
    gl.uniform2f(uniform('size'), curtain.width, curtain.height);
    gl.uniform2f(uniform('corner'), grid.x, grid.y);
    gl.uniform1f(uniform('cell'), cell);
    gl.uniform1f(uniform('lift'), LIFT * density);
    gl.uniform3f(uniform('back'), ...readColor(getComputedStyle(document.body).backgroundColor));
    for (const n of [1, 2, 3]) {
      curtain.style.color = `var(--grain-${n})`;
      gl.uniform3f(uniform(`grain${n}`), ...readColor(getComputedStyle(curtain).color));
    }
    const time = uniform('t');

    return (t) => {
      gl.uniform1f(time, t);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    };
  }
}
