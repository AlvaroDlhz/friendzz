/**
 * Para una fila que no puede partirse en dos: si lo de dentro no cabe, sube
 * `data-tight` de 1 a `levels` hasta que quepa. Qué se encoge en cada paso lo
 * dice el CSS. Se mide de verdad, porque cada idioma ocupa distinto.
 */
export function fit(row: HTMLElement, levels: number) {
  function measure() {
    for (let level = 0; level <= levels; level++) {
      row.dataset.tight = String(level);
      if (row.scrollWidth <= row.clientWidth) return;
    }
  }
  const resized = new ResizeObserver(measure);
  const changed = new MutationObserver(measure);
  resized.observe(row);
  changed.observe(row, {
    childList: true,
    characterData: true,
    subtree: true,
    // La pestaña abierta puede ser la única con nombre, y cada uno mide distinto.
    attributeFilter: ['aria-selected'],
  });
  measure();
  // Con la letra de la app ya cargada cambian los anchos.
  void document.fonts.ready.then(measure);
  return {
    destroy() {
      resized.disconnect();
      changed.disconnect();
    },
  };
}
