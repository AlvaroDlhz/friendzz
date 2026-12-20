// Pasar páginas con la rueda: un gesto, un paso. Un ratón manda un evento por
// muesca; un panel táctil, decenas por gesto, y sigue mandando por inercia
// cuando ya se han levantado los dedos.

/** Lo mínimo entre dos pasos: girando deprisa se puede parar donde se quiere. */
const PAUSE = 90;
/** Sin eventos durante este rato, el siguiente es otro gesto. */
const GAP = 160;
/** Recorrido del panel táctil para el primer paso, y para cada uno que sigue. */
const FIRST = 60;
const NEXT = 320;
/** Lo que dura el arranque de un gesto fuerte: tampoco cuenta para el segundo. */
const SETTLE = 250;

/** Si algo entre `from` y `root` (incluido) tiene su propio desplazamiento. */
function scrolls(from: EventTarget | null, root: Element): boolean {
  for (let el = from as Element | null; el; el = el.parentElement) {
    if (el.scrollHeight > el.clientHeight + 1) {
      const how = getComputedStyle(el).overflowY;
      if (how === 'auto' || how === 'scroll') return true;
    }
    if (el === root) return false;
  }
  return false;
}

/**
 * Devuelve quien atiende `wheel` y llama a `step` con 1 (hacia abajo) o -1.
 * `root` es hasta dónde se mira si hay algo que desplazar en su lugar.
 */
export function stepper(step: (by: 1 | -1) => void, root: () => Element | undefined) {
  let last = 0; // cuándo llegó el último evento
  let stepped = -Infinity; // cuándo se dio el último paso
  let dir = 0;
  let notched = false; // este gesto es de rueda con muescas
  let moved = false; // este gesto ya ha dado un paso
  let travel = 0;
  let previous = 0;

  return (e: WheelEvent) => {
    // Con Ctrl es el zoom del navegador; con Mayús, o de lado, otro eje.
    if (e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return;
    const limit = root();
    if (!limit || scrolls(e.target, limit)) return;

    const by = e.deltaY > 0 ? 1 : -1;
    const size = Math.abs(e.deltaY);
    if (e.timeStamp - last > GAP || by !== dir) {
      // Una muesca son 120 unidades, sea cual sea el tamaño de la pantalla.
      const units = Math.abs((e as WheelEvent & { wheelDeltaY?: number }).wheelDeltaY ?? 0);
      notched = e.deltaMode !== 0 || (units > 0 && units % 120 === 0);
      moved = false;
      travel = 0;
      previous = 0;
      dir = by;
    }
    last = e.timeStamp;

    if (!notched) {
      // Tras el primer paso, lo que va frenando es inercia y no cuenta.
      if (!moved || (size >= previous && e.timeStamp - stepped > SETTLE)) travel += size;
      previous = size;
      if (travel < (moved ? NEXT : FIRST)) return;
    }
    if (e.timeStamp - stepped < PAUSE) return;
    stepped = e.timeStamp;
    moved = true;
    travel = 0;
    step(by);
  };
}
