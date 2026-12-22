// El escritorio, con ratón, igual que en main: las mismas pantallas a cuatro
// anchos y el mismo dibujo en el tablero. Se pasa main, la versión nueva y main
// otra vez, para distinguir un cambio de lo que ya varía solo.
//
// Si el cambio de diseño es a propósito, este recorrido lo marca igualmente: las
// capturas *-diferencia.png enseñan en rojo qué ha cambiado, para confirmarlo.
//
// partes: entrada chat tablero
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { compare, read } from './comun/png.mjs';
import { ok, recorrido, salida, sleep, until } from './comun/recorrido.mjs';

const ANCHOS = [1024, 1280, 1440, 1920];
// Sin PARTE se pasa todo.
const toca = (parte) => !process.env.PARTE || process.env.PARTE === parte;
const PASADAS = [
  ['base', 'main'],
  ['rama', 'nueva'],
  ['base', 'control'],
];

await recorrido(async ({ a, leo, T, version }) => {
  const fotos = {};
  const dibujos = {};
  const items = async () =>
    (await leo.call('board', T))
      .filter((x) => !x.deleted && x.data)
      .map((x) => ({ id: x.id, ...JSON.parse(x.data) }));

  // Sin animaciones ni cursor, para que dos fotos de lo mismo sean iguales.
  const quieto = () =>
    a.run(`(() => {
      const s = document.createElement('style');
      s.textContent = '*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important}';
      document.head.append(s);
      document.activeElement?.blur?.();
      for (const v of document.querySelectorAll('video')) { v.pause(); v.currentTime = 0; }
      return document.documentElement.dataset.tablet === undefined;
    })()`);
  const foto = async (pasada, pantalla) => {
    const franja = await a.run(`document.querySelector('.banner.warn .text')?.textContent.trim() ?? ''`);
    if (franja) console.log(`  nota: ${pasada}, ${pantalla}: sale la franja «${franja.slice(0, 48)}…», que no se compara`);
    if (!(await quieto())) ok(false, `${pasada}: ${pantalla} se ve como escritorio`);
    for (const w of ANCHOS) {
      await a.raton(w, 900);
      await sleep(350);
      const name = `${pantalla}-${w}`;
      (fotos[name] ??= {})[pasada] = await a.png();
    }
    await a.raton(1280, 900);
  };
  // Cada versión tiene que llegar del servidor, no de la copia guardada.
  const limpia = () =>
    a.run(`(async () => {
      for (const r of (await navigator.serviceWorker?.getRegistrations()) ?? []) await r.unregister();
      for (const k of await caches.keys()) await caches.delete(k);
    })()`);

  const raton = (type, [x, y], buttons = 0, modifiers = 0) => {
    const button = type === 'mouseMoved' && !buttons ? 'none' : 'left';
    return a.send('Input.dispatchMouseEvent', { type, x, y, button, buttons, clickCount: 1, modifiers });
  };
  const arrastra = async (points, modifiers = 0) => {
    await raton('mouseMoved', points[0]);
    await raton('mousePressed', points[0], 1, modifiers);
    for (let i = 1; i < points.length; i++)
      for (let j = 1; j <= 6; j++) {
        const [[x, y], [u, v]] = [points[i - 1], points[i]];
        await raton('mouseMoved', [x + ((u - x) * j) / 6, y + ((v - y) * j) / 6], 1, modifiers);
        await sleep(12);
      }
    await raton('mouseReleased', points.at(-1), 0, modifiers);
    await sleep(150);
  };
  const clic = async (point) => {
    await raton('mousePressed', point, 1);
    await raton('mouseReleased', point);
  };
  const pulsa = (sel, re) =>
    a.run(
      `[...document.querySelectorAll('${sel}')].find((b) => ${re}.test(b.title + ' ' + b.innerText)).click()`,
    );
  const herramienta = (re) =>
    a.run(
      `[...document.querySelectorAll('.board .toolbar button')].find((b) => ${re}.test(b.title)).click()`,
    );

  // Con el servidor ya visto una vez, no quedan avisos sin leer que cambien
  // entre la primera pasada y las demás.
  await pulsa('.rail .row', '/Prueba/');
  await sleep(1500);

  // Cuando la versión nueva manda algo que main no conoce, en main sale una franja
  // que baja todo lo demás. Es lo previsto: se quita para comparar el resto, y se dice.
  await a.send('Page.addScriptToEvaluateOnNewDocument', {
    source: `addEventListener('DOMContentLoaded', () => {
      const s = document.createElement('style');
      s.textContent = '.banner.warn{display:none!important}';
      document.head.append(s);
    })`,
  });

  for (const [dist, pasada] of PASADAS) {
    version(dist);
    await a.raton(1280, 900);

    if (toca('entrada')) {
      await a.go(`http://nueva-${pasada}.localhost:${a.port}/`);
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
    }
    if (!toca('chat') && !toca('tablero')) continue;

    await a.go(`${a.origin}/`);
    await sleep(800);
    await limpia();
    await a.load();
    console.log(
      `  ${pasada}:`,
      await a.run(`[...document.scripts].map((s) => s.src.split('/').at(-1)).join()`),
    );
    if (toca('chat')) {
      await pulsa('.rail button', '/Inicio/');
      await sleep(400);
      await foto(pasada, 'inicio');
    }
    await pulsa('.rail .row', '/Prueba/');
    await sleep(700);
    if (toca('chat')) await foto(pasada, 'chat');
    if (!toca('tablero')) {
      await limpia();
      continue;
    }

    // El tablero, vacío y dibujado siempre igual.
    const ids = (await items()).map((x) => x.id);
    if (ids.length) await leo.call('boardDel', { ...T, ids });
    await sleep(500);
    await a.run(`localStorage.removeItem('friendzz.tablero.barra')`);
    await pulsa('.chat header .tabs button', '/Tablero/');
    await until('el tablero vacío', async () => (await items()).length === 0);
    await sleep(900);
    await a.run(`document.querySelector('.corner .zoom').click()`);
    await sleep(200);
    const [X, Y] = await a.at('.board canvas');
    const p = (x, y) => [Math.round(X + x), Math.round(Y + y)];
    await herramienta('/Lápiz|libre/');
    await arrastra([p(-350, -200), p(-300, -150), p(-250, -210), p(-200, -150)]);
    await herramienta('/Rectángulo/');
    await arrastra([p(-100, -200), p(60, -100)]);
    await herramienta('/Elipse|Círculo|Óvalo/');
    await arrastra([p(120, -200), p(260, -110)]);
    await herramienta('/Flecha/');
    await arrastra([p(-300, 0), p(-160, 40)]);
    await herramienta('/^Línea/');
    await arrastra([p(-100, 0), p(40, 50)], 8);
    await herramienta('/^Texto/');
    await clic(p(150, 0));
    await sleep(400);
    await a.type('Mirador');
    await a.key('Escape');
    await sleep(300);
    // Mover, estirar, elegir varios y empujarlos con el teclado.
    await herramienta('/Seleccionar/');
    await arrastra([p(-100, -150), p(-60, -130)]);
    await arrastra([p(107, -73), p(147, -33)]);
    await arrastra([p(40, 50), p(80, 90)]);
    await clic(p(-350, 250));
    await arrastra([p(-380, -240), p(-150, -120)]);
    await a.key('ArrowRight');
    // Borrar, deshacer y volver a borrar.
    await herramienta('/Borrador|Goma/');
    await arrastra([p(-240, -20), p(-220, 80)]);
    await arrastra([p(190, -230), p(190, -60)]);
    await sleep(500);
    await pulsa('.board button', '/^Deshacer/');
    await sleep(300);
    await arrastra([p(-325, -230), p(-320, -100)]);
    await herramienta('/Seleccionar/');
    await sleep(2000);
    dibujos[pasada] = (await items())
      .sort((x, y) => x.z - y.z || x.x - y.x || x.y - y.y)
      .map(({ id, ...x }) => JSON.stringify(x));
    await raton('mouseMoved', p(-50, 250));
    await foto(pasada, 'tablero');
    await a.run(`document.querySelector('.board canvas').dispatchEvent(new WheelEvent('wheel',
      { deltaY: -200, ctrlKey: true, clientX: ${X}, clientY: ${Y}, bubbles: true, cancelable: true }))`);
    await sleep(300);
    await foto(pasada, 'tablero-ampliado');
    await limpia();
  }

  if (toca('tablero')) {
    const { main, nueva, control } = dibujos;
    ok(main.length > 3, 'se dibuja en el tablero');
    if (JSON.stringify(main) !== JSON.stringify(control))
      console.log('  nota: main no dibuja igual dos veces', main, control);
    ok(
      JSON.stringify(main) === JSON.stringify(nueva) || { main, nueva },
      'dibujar con el ratón guarda lo mismo que main',
    );
  }

  ok(Object.keys(fotos).length > 0, 'hay capturas que comparar');
  for (const [name, f] of Object.entries(fotos)) {
    const r = compare(read(f.main), read(f.nueva), read(f.control));
    writeFileSync(join(salida, `${name}-main.png`), f.main);
    writeFileSync(join(salida, `${name}-nueva.png`), f.nueva);
    if (r.changed && r.picture) writeFileSync(join(salida, `${name}-diferencia.png`), r.picture);
    if (r.noise) console.log(`  nota: en ${name} varían solos ${r.noise} puntos, que no cuentan`);
    ok(r.changed === 0 || `${r.changed} puntos, en ${r.box}`, `${name}: igual que main`);
  }
});
