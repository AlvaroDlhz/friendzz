// Las tabletas, igual que en main: las mismas pantallas a tres tamaños, con main,
// la versión nueva y main otra vez, como en `escritorio.mjs`. El teléfono
// comparte con ellas casi todas las piezas y no puede cambiarlas.
//
// Si el cambio es a propósito, lo marca igualmente: las capturas *-diferencia.png
// enseñan en rojo qué ha cambiado.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { compare, read } from './comun/png.mjs';
import { ok, recorrido, salida, sleep, until } from './comun/recorrido.mjs';

const TAMAÑOS = [
  [1180, 820],
  [820, 1180],
  [1024, 768],
];
const PASADAS = [
  ['base', 'main'],
  ['rama', 'nueva'],
  ['base', 'control'],
];

await recorrido(async ({ a, version }) => {
  const fotos = {};
  const foto = async (pasada, pantalla) => {
    await a.run(`(() => {
      const s = document.createElement('style');
      s.textContent = '*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important}' +
        // La otra persona usa la versión nueva: main le avisa de recargar, con razón.
        '.banner.warn{display:none!important}';
      document.head.append(s);
      document.activeElement?.blur?.();
      for (const v of document.querySelectorAll('video')) { v.pause(); v.currentTime = 0; }
    })()`);
    for (const [w, h] of TAMAÑOS) {
      await a.size(w, h);
      await sleep(350);
      const aspecto = await a.run(`document.documentElement.dataset.tablet`);
      if (!['columns', 'drawers'].includes(aspecto)) ok(false, `${pasada}: ${pantalla} se ve como tableta`);
      const name = `${pantalla}-${w}x${h}`;
      (fotos[name] ??= {})[pasada] = await a.png();
    }
    await a.size(1180, 820);
    await sleep(200);
  };
  // Cada versión tiene que llegar del servidor, no de la copia guardada.
  const limpia = () =>
    a.run(`(async () => {
      for (const r of (await navigator.serviceWorker?.getRegistrations()) ?? []) await r.unregister();
      for (const k of await caches.keys()) await caches.delete(k);
    })()`);
  const pulsa = (sel, re) =>
    a.run(`(() => {
      const b = [...document.querySelectorAll('${sel}')].find((b) => ${re}.test(b.title + ' ' + (b.ariaLabel ?? '') + ' ' + b.textContent));
      if (!b) throw new Error('no está ${sel} ' + ${re});
      b.click();
    })()`);
  const abierto = async (que) => ok(await a.hay(`!!document.querySelector('${que}')`, 8), `se abre ${que}`);

  await a.size(1180, 820);
  await pulsa('.rail .row', '/Prueba/');
  await sleep(1500);

  for (const [dist, pasada] of PASADAS) {
    version(dist);
    await a.size(1180, 820);
    await a.go(`http://igual-${pasada}.localhost:${a.port}/`);
    await until(
      'la portada',
      () => a.run(`document.readyState==='complete'&&!!document.querySelector('nav')`),
      40,
    );
    await sleep(1200);
    await foto(pasada, 'portada');
    await until(
      'el alta',
      () =>
        a.run(`(() => {
          if (document.querySelector('#name')) return true;
          [...document.querySelectorAll('nav button')].find((b) => /Abrir friendzz/.test(b.innerText))?.click();
          return false;
        })()`),
      40,
    );
    await sleep(500);
    await foto(pasada, 'alta');
    await limpia();

    await a.go(`${a.origin}/`);
    await sleep(800);
    await limpia();
    await a.load();
    await pulsa('.rail button', '/Inicio/');
    await sleep(400);
    await foto(pasada, 'inicio');
    await pulsa('.rail button', '/Ajustes/');
    await abierto('dialog[open] .layout');
    await foto(pasada, 'ajustes');
    await pulsa('dialog[open] .nav button', '/Privacidad/');
    await sleep(500);
    await foto(pasada, 'ajustes-privacidad');
    await a.key('Escape');
    await sleep(600);
    await pulsa('.rail .row', '/Prueba/');
    await sleep(800);
    await foto(pasada, 'chat');
    await a.hold(`([...document.querySelectorAll('.msg .bubble')].at(-1))`);
    await abierto('.menu');
    await foto(pasada, 'menu-mensaje');
    await a.key('Escape');
    await sleep(500);
    await pulsa('.sidebar button', '/Ajustes del servidor/');
    await abierto('dialog[open] .layout');
    await foto(pasada, 'ajustes-servidor');
    await a.key('Escape');
    await sleep(600);
    await pulsa('.chat header .tabs button', '/Tablero/');
    await sleep(1200);
    await foto(pasada, 'tablero');
    await pulsa('.chat header .tabs button', '/Chat/');
    await sleep(300);
    await limpia();
  }

  ok(Object.keys(fotos).length === 9 * TAMAÑOS.length, 'hay capturas de todas las pantallas');
  for (const [name, f] of Object.entries(fotos)) {
    const r = compare(read(f.main), read(f.nueva), read(f.control));
    writeFileSync(join(salida, `${name}-main.png`), f.main);
    writeFileSync(join(salida, `${name}-nueva.png`), f.nueva);
    if (r.changed && r.picture) writeFileSync(join(salida, `${name}-diferencia.png`), r.picture);
    if (r.noise) console.log(`  nota: en ${name} varían solos ${r.noise} puntos, que no cuentan`);
    ok(r.changed === 0 || `${r.changed} puntos, en ${r.box}`, `${name}: igual que main`);
  }
});
