// Salidas suaves de ventanas y menús. Al cerrarse, Svelte quita la pieza al
// momento; aquí se deja una copia muerta que se desvanece en su sitio. Así la
// app nunca espera a una animación para seguir, ni puede reabrirse a medias.

const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** Una duración de `app.css` (`--d-…`), en milisegundos. */
function duration(name: string): number {
  return parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || 0;
}

/**
 * Para la raíz de una pieza flotante (`position: fixed`): se desvanece al
 * cerrarse. Con `veil`, también el fondo oscuro de una ventana.
 */
export function leaves(node: HTMLElement, { veil = false }: { veil?: boolean } = {}) {
  // Al salir del documento se olvida por dónde iba cada lista: se apunta antes.
  const scrolled = new Map<Element, number>();
  const note = (e: Event) => {
    const el = e.target as Element;
    scrolled.set(el, el.scrollTop);
  };
  node.addEventListener('scroll', note, { capture: true, passive: true });

  return {
    destroy() {
      node.removeEventListener('scroll', note, true);
      if (reduced()) return;
      const ghost = node.cloneNode(true) as HTMLElement;
      ghost.inert = true;
      ghost.setAttribute('aria-hidden', 'true');
      Object.assign(ghost.style, { animation: 'none', pointerEvents: 'none' });
      const parts: HTMLElement[] = [ghost];
      if (veil) {
        ghost.setAttribute('open', '');
        Object.assign(ghost.style, { position: 'fixed', inset: '0', margin: 'auto', zIndex: '61' });
        const shade = document.createElement('div');
        Object.assign(shade.style, {
          position: 'fixed',
          inset: '0',
          zIndex: '60',
          background: 'var(--scrim)',
          pointerEvents: 'none',
        });
        parts.unshift(shade);
      }
      document.body.append(...parts);
      const from = [node, ...node.querySelectorAll('*')];
      const to = [ghost, ...ghost.querySelectorAll('*')];
      for (const [el, top] of scrolled) {
        const twin = to[from.indexOf(el)];
        if (twin) twin.scrollTop = top;
      }
      const ms = duration('--d-fast');
      for (const part of parts) {
        const away = part === ghost ? { opacity: 0, transform: 'scale(0.98)' } : { opacity: 0 };
        part.animate([{ opacity: 1 }, away], { duration: ms, easing: 'ease-in', fill: 'forwards' });
      }
      // Con reloj y no al acabar la animación: en segundo plano no avanza.
      setTimeout(() => parts.forEach((part) => part.remove()), ms);
    },
  };
}

/**
 * Lo que acaba de cambiar llega desde abajo (`1`) o desde arriba (`-1`). Si
 * cambia otra vez antes de acabar, empieza de nuevo: no hay que esperarla.
 */
export function arrives(node: HTMLElement, from: 1 | -1) {
  if (reduced()) return;
  for (const running of node.getAnimations()) running.cancel();
  node.animate(
    [
      { opacity: 0.3, transform: `translateY(${from * 16}px)` },
      { opacity: 1, transform: 'none' },
    ],
    {
      duration: duration('--d-base'),
      easing: getComputedStyle(node).getPropertyValue('--ease-out').trim() || 'ease-out',
    },
  );
}
