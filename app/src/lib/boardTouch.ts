// El tablero con las manos: un dedo mueve o dibuja, dos desplazan y amplían, y
// el lápiz dibuja. Decide qué hace cada contacto; lo de siempre (dibujar, mover,
// borrar) lo sigue haciendo el tablero.

export interface Point {
  x: number;
  y: number;
}

interface Hands {
  /** Deshace lo que el dedo tuviera a medias. */
  abandon: () => void;
  /** Lo da por bueno tal como está, como si se levantara el dedo. */
  finish: () => void;
  /** Hay a medias algo que se perdería: un trazo, un borrado, algo movido. */
  working: () => boolean;
  /** Lleva `from` a `to`, en puntos de pantalla, y amplía ahí mismo. */
  pinch: (from: Point, to: Point, scale: number) => void;
  /** La herramienta elegida pinta o borra. */
  paints: () => boolean;
  /** Es la primera vez que se usa un lápiz en este aparato. */
  onpen: () => void;
}

/** Tras levantar el lápiz, la mano sigue un momento apoyada. */
const PALM_MS = 500;
/** Un contacto más ancho que esto no es un dedo. */
const PALM_PX = 70;
/** Tan lejos, o tanto rato y algo lejos, ya no son dos dedos que llegan a la vez. */
const FIRM_PX = 30;
const FIRM_MS = 250;
/** Lo que tiembla un dedo que solo quería tocar. */
export const SHAKY_PX = 10;
/** Un gesto que nace tan al borde puede ser del sistema: volver, ir a inicio. */
const EDGE_PX = 24;
const PEN_KEY = 'friendzz.tablero.lapiz';

export class BoardTouch {
  /** Con qué se tocó por última vez: el dedo necesita agarres más grandes. */
  finger = false;
  #hands: Hands;
  /** Los dedos apoyados, sin contar la palma. */
  #touches = new Map<number, Point>();
  /** Quién lleva lo que el tablero tiene en marcha. */
  #active: number | null = null;
  /** Ya hubo dos dedos: hasta soltarlos todos, uno solo no hace nada. */
  #pinched = false;
  #penAt = -Infinity;
  #penDown = false;
  #from: Point = { x: 0, y: 0 };
  #since = 0;
  #travel = 0;
  #atEdge = false;

  constructor(hands: Hands) {
    this.#hands = hands;
  }

  static get penKnown(): boolean {
    try {
      return localStorage.getItem(PEN_KEY) === '1';
    } catch {
      return false;
    }
  }

  /** El dedo todavía no se ha movido lo bastante como para querer arrastrar. */
  get still(): boolean {
    return this.finger && this.#travel < SHAKY_PX;
  }

  /** El lápiz dibuja o acaba de hacerlo: lo que toque la mano es la palma. */
  get palm(): boolean {
    return this.#penDown || performance.now() - this.#penAt < PALM_MS;
  }

  get penDown(): boolean {
    return this.#penDown;
  }

  get penAt(): number {
    return this.#penAt;
  }

  /** Lo que hay a medias va en serio: un roce no puede llevárselo. */
  get firm(): boolean {
    const lasting = performance.now() - this.#since >= FIRM_MS && this.#travel >= SHAKY_PX;
    return this.#hands.working() && (this.#travel >= FIRM_PX || lasting);
  }

  /** Si ese contacto sigue contando. Quien lo suelte fuera del lienzo, avisa. */
  holds(id: number): boolean {
    return this.#touches.has(id) || this.#active === id;
  }

  /** Olvida todos los contactos: cambia con qué se maneja el tablero. */
  reset() {
    this.#touches.clear();
    this.#active = null;
    this.#pinched = false;
    this.#penDown = false;
    this.finger = false;
  }

  /** Cierra lo que haya a medias: lo que va en serio se queda. */
  stop() {
    if (this.firm) this.#hands.finish();
    else this.#hands.abandon();
  }

  #begin(id: number, e: PointerEvent, at: Point) {
    this.#active = id;
    this.#from = at;
    this.#since = performance.now();
    this.#travel = 0;
    this.#atEdge =
      Math.min(e.clientX, e.clientY, innerWidth - e.clientX, innerHeight - e.clientY) < EDGE_PX;
  }

  /** Qué hacer con un contacto nuevo: `board`, lo de siempre. */
  down(e: PointerEvent, at: Point, fingerPaints: boolean): 'ignore' | 'pan' | 'board' {
    this.finger = e.pointerType === 'touch';
    if (e.pointerType === 'pen') {
      // La palma suele llegar antes que la punta: lo que hiciera, fuera.
      if (this.#active !== null) this.stop();
      this.#touches.clear();
      this.#penDown = true;
      this.#penAt = performance.now();
      this.#begin(e.pointerId, e, at);
      if (!BoardTouch.penKnown) {
        try {
          localStorage.setItem(PEN_KEY, '1');
        } catch {
          // Sin dónde guardarlo, se repetirá la próxima vez.
        }
        this.#hands.onpen();
      }
      return 'board';
    }
    if (e.pointerType !== 'touch') {
      this.#begin(e.pointerId, e, at);
      return 'board';
    }
    if (this.palm) return 'ignore';
    if (BoardTouch.penKnown && Math.max(e.width, e.height) > PALM_PX) return 'ignore';
    // El primero de todos los dedos: si quedaba otro apuntado, ya no está.
    if (e.isPrimary && this.#touches.size > 0) {
      if (this.#active !== null) this.stop();
      this.#active = null;
      this.#touches.clear();
      this.#pinched = false;
    }
    // Un roce mientras se dibuja no es un segundo dedo: el trazo sigue.
    if (this.#touches.size === 1 && this.#active !== null && this.firm) return 'ignore';
    this.#touches.set(e.pointerId, at);
    if (this.#touches.size > 1) {
      if (this.#active !== null) this.#hands.abandon();
      this.#active = null;
      this.#pinched = true;
      return 'ignore';
    }
    if (this.#pinched) return 'ignore';
    this.#begin(e.pointerId, e, at);
    return this.#hands.paints() && !fingerPaints ? 'pan' : 'board';
  }

  /** `true` si el movimiento no es para el tablero. */
  move(e: PointerEvent, at: Point): boolean {
    if (e.pointerType === 'pen') this.#penAt = performance.now();
    if (e.pointerId === this.#active) {
      this.#travel = Math.max(this.#travel, Math.hypot(at.x - this.#from.x, at.y - this.#from.y));
    }
    const last = this.#touches.get(e.pointerId);
    if (last && this.#touches.size > 1) {
      const [a, b] = [...this.#touches.keys()];
      if (e.pointerId !== a && e.pointerId !== b) return true;
      const before = span(this.#touches.get(a)!, this.#touches.get(b)!);
      this.#touches.set(e.pointerId, at);
      const after = span(this.#touches.get(a)!, this.#touches.get(b)!);
      this.#hands.pinch(before.mid, after.mid, before.gap > 1 ? after.gap / before.gap : 1);
      return true;
    }
    if (last) this.#touches.set(e.pointerId, at);
    // El lápiz en el aire y el ratón pasan; otro contacto apoyado, no.
    return e.pointerId !== this.#active && e.pointerType === 'touch';
  }

  /** `true` si no es de quien lleva lo que hay en marcha. */
  up(e: PointerEvent): boolean {
    this.#touches.delete(e.pointerId);
    if (this.#touches.size === 0) this.#pinched = false;
    if (e.pointerType === 'pen') {
      this.#penDown = false;
      this.#penAt = performance.now();
    }
    if (e.pointerId !== this.#active) return true;
    this.#active = null;
    // El sistema se queda con el dedo. Si venía del borde, el gesto era suyo; si
    // no (al girar la tableta, por ejemplo), lo que ya iba en serio se conserva.
    if (e.type === 'pointercancel' && e.pointerType === 'touch') {
      if (this.#atEdge) this.#hands.abandon();
      else this.stop();
      return true;
    }
    return false;
  }
}

function span(a: Point, b: Point) {
  return { mid: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, gap: Math.hypot(a.x - b.x, a.y - b.y) };
}
