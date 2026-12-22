// Arrastrar un dibujo mientras Leo cambia el mismo: al soltar no se pisa lo
// suyo. Con ratón, y con el dedo en tableta y en teléfono. Con la versión de main se comprueba, además,
// que la prueba nota el fallo.
// necesita: app/src/components/Board.svelte app/src/lib/board.ts
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';
import { camino, telefono } from './comun/telefono.mjs';

const ROJO = '#ff0000';

await recorrido(async (todo) => {
  const { a, leo, T, version } = todo;
  const todos = async () =>
    (await leo.call('board', T)).filter((x) => !x.deleted && x.data).map((x) => ({ id: x.id, ...JSON.parse(x.data) }));
  const cual = async (id) => (await todos()).find((x) => x.id === id);
  const pon = (...it) => leo.call('boardPut', { ...T, items: it.map(({ id, ...x }) => ({ id, data: JSON.stringify(x) })) });
  const quita = (...ids) => leo.call('boardDel', { ...T, ids });
  const id = (n) => n.toString(16).padStart(32, 'a');
  const base = { color: '#9fd0ab', size: 4 };
  const RECT = { id: id(1), t: 'rect', x: 0, y: 0, w: 200, h: 120, ...base, z: 1 };
  const LINEA = { id: id(2), t: 'line', x: 0, y: 200, w: 200, h: 0, ...base, z: 2 };
  const TEXTO = { id: id(3), t: 'text', x: 260, y: 0, w: 110, h: 30, ...base, size: 24, text: 'Mirador', z: 3 };
  const boton = (re) =>
    `([...document.querySelectorAll('.board button')].find((b) => ${re}.test((b.title || '') + (b.ariaLabel || ''))))`;
  /** En teléfono se toca de verdad: la barra es otra y puede haber que deslizarla. */
  let tel = null;
  const pulsa = (re) => (tel ? tel.busca(boton(re)) : a.run(`${boton(re)}.click()`));

  let dedo = false;
  const baja = ([x, y]) =>
    dedo ? a.T('touchStart', [[x, y]]) : a.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', buttons: 1, clickCount: 1 });
  const lleva = async ([x1, y1], [x2, y2], n = 6) => {
    for (let i = 1; i <= n; i++) {
      const [x, y] = [x1 + ((x2 - x1) * i) / n, y1 + ((y2 - y1) * i) / n];
      if (dedo) await a.T('touchMove', [[x, y]]);
      else await a.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'left', buttons: 1 });
      await sleep(20);
    }
  };
  const suelta = ([x, y]) =>
    dedo ? a.T('touchEnd', []) : a.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', buttons: 0, clickCount: 1 });

  let P;
  /** Abre el tablero y averigua dónde cae en la pantalla. */
  const abre = async () => {
    if (tel) await camino(todo, tel).general();
    else {
      await a.load();
      await a.run(`[...document.querySelectorAll('.rail .row')].find((b) => /^Prueba/.test(b.title || b.innerText.replace(/^P\\s+/, '')) || /Prueba/.test(b.innerText)).click()`);
      await until('que salga el chat', () => a.run(`!![...document.querySelectorAll('.chat header .tabs button')].find((b) => /Tablero/.test(b.title + b.innerText))`), 20);
    }
    const viejos = (await todos()).map((x) => x.id);
    if (viejos.length) await quita(...viejos);
    await pon(RECT, LINEA, TEXTO);
    const pestana = `([...document.querySelectorAll('.chat header .tabs button')].find((b) => /Tablero/.test(b.title + b.innerText)))`;
    if (!tel) await a.run(`${pestana}.click()`);
    else if (await a.at(pestana)) await tel.busca(pestana);
    else {
      await a.tap('.compose .extra');
      await tel.busca(`([...document.querySelectorAll('.menu button')].find((b) => b.innerText.includes('Tablero')))`);
    }
    await sleep(1500);
    await pulsa('/Rectángulo/');
    const marco = await a.run(`(() => { const r = document.querySelector('.board canvas').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()`);
    const [x, y] = [marco[0] + 40, marco[1] + marco[3] - 160];
    await baja([x, y]);
    await lleva([x, y], [x + 60, y + 60]);
    await suelta([x + 60, y + 60]);
    let k;
    await until('que llegue el de medir', async () => (k = (await todos()).find((i) => i.t === 'rect' && i.id !== id(1))), 10);
    const z = await a.run(`+document.querySelector('.corner .zoom').innerText.replace('%', '') / 100`);
    P = (wx, wy) => [(wx - k.x) * z + x, (wy - k.y) * z + y];
    await quita(k.id);
    await sleep(500);
  };
  /** Todo en su sitio y nada seleccionado; con `en`, se selecciona lo que haya ahí. */
  const listo = async (en) => {
    await pon(RECT, LINEA, TEXTO);
    await sleep(500);
    await pulsa('/Seleccionar/');
    const vacio = P(-60, 60); // lejos de la barra de herramientas
    await baja(vacio);
    await suelta(vacio);
    await sleep(120);
    if (!en) return;
    await baja(en);
    await suelta(en);
    await sleep(500);
  };
  /** Arrastra; a medio camino, otra persona hace `cambio`; se suelta sin moverse más o tras seguir. */
  const arrastra = async (de, dx, dy, cambio, sigue = true) => {
    const medio = [de[0] + dx / 2, de[1] + dy / 2];
    const fin = sigue ? [de[0] + dx, de[1] + dy] : medio;
    await baja(de);
    await lleva(de, medio);
    await cambio();
    await sleep(900);
    if (sigue) await lleva(medio, fin);
    await suelta(fin);
    await sleep(900);
  };
  const borde = () => P(60, 0);
  const rojo = (item) => () => pon({ ...item, color: ROJO });

  const casos = async (como) => {
    let r;
    await listo();
    await arrastra(borde(), 120, 80, rojo(RECT));
    r = await cual(id(1));
    ok((r?.x > 40 && r.color === ROJO) || r, `${como}: al mover, se queda el color que puso otra persona`);
    await pulsa('/^Deshacer/');
    await sleep(700);
    r = await cual(id(1));
    ok((Math.abs(r?.x) < 2 && r.color === ROJO) || r, `${como}: y al deshacer, vuelve a su sitio con ese color`);

    await listo();
    await arrastra(borde(), 120, 80, rojo(RECT), false);
    r = await cual(id(1));
    ok((r?.x > 20 && r.color === ROJO) || r, `${como}: también si se suelta sin moverlo más`);

    await listo();
    await arrastra(P(300, 15), 60, 80, () => pon({ ...TEXTO, text: 'Mirador del norte', w: 230 }));
    r = await cual(id(3));
    ok((r?.y > 30 && r.text === 'Mirador del norte' && r.w > 150) || r, `${como}: al mover un texto, se queda lo que escribió otra persona`);

    await listo(borde());
    const [ex, ey] = P(200, 120);
    await arrastra([ex + 6, ey + 6], 80, 60, rojo(RECT));
    r = await cual(id(1));
    ok((r?.w > 230 && r.color === ROJO) || r, `${como}: al ampliar`);

    await listo(borde());
    const [gx, gy] = P(100, 0);
    await arrastra([gx, gy - 28], 120, 40, rojo(RECT));
    r = await cual(id(1));
    ok((Math.abs(r?.r ?? 0) > 0.1 && r.color === ROJO) || r, `${como}: al girar`);

    await listo(P(100, 200));
    await arrastra(P(200, 200), 60, 60, rojo(LINEA));
    r = await cual(id(2));
    ok((r?.h > 20 && r.color === ROJO) || r, `${como}: al tirar de la punta de una línea`);

    await listo();
    await arrastra(borde(), 120, 80, () => quita(id(1)));
    ok(!(await cual(id(1))), `${como}: lo que borra otra persona no vuelve a salir`);

    await listo();
    await arrastra(borde(), 120, 80, () => pon({ ...RECT, x: -300 }));
    r = await cual(id(1));
    ok((r?.x > 40) || r, `${como}: si lo mueven dos a la vez, queda donde lo suelta el último`);

    // Los tres a la vez, elegidos con un recuadro: otra persona pinta uno y borra otro.
    const elige = async () => {
      await listo();
      const [desde, hasta] = [P(-40, -60), P(420, 240)];
      await baja(desde);
      await lleva(desde, hasta);
      await suelta(hasta);
      await sleep(500);
    };
    const pintaYBorra = (pinta, borra) => async () => {
      await rojo(pinta)();
      await quita(borra.id);
    };
    const tres = async () => [await cual(id(1)), await cual(id(2)), await cual(id(3))];

    await elige();
    await arrastra(borde(), 120, 80, pintaYBorra(TEXTO, LINEA));
    r = await tres();
    ok(
      (r[0]?.x > 40 && r[0].color === base.color && !r[1] && r[2]?.x > 300 && r[2].color === ROJO &&
        Math.abs(r[0].x - (r[2].x - 260)) < 1 && Math.abs(r[0].y - r[2].y) < 1) || r,
      `${como}: varios a la vez, uno pintado y otro borrado, y los que quedan se mueven juntos`,
    );
    await pulsa('/^Deshacer/');
    await sleep(700);
    r = await tres();
    ok(
      (Math.abs(r[0]?.x) < 2 && !r[1] && Math.abs(r[2]?.x - 260) < 2 && r[2].color === ROJO) || r,
      `${como}: y al deshacer vuelven los dos, con el color nuevo y sin el borrado`,
    );

    await elige();
    await arrastra(borde(), 120, 80, pintaYBorra(TEXTO, RECT));
    r = await tres();
    ok(
      (!r[0] && r[1]?.x > 40 && r[2]?.x > 300 && r[2].color === ROJO) || r,
      `${como}: varios a la vez, si borran el que se agarró los demás siguen`,
    );

    await elige();
    const [vx, vy] = P(370, 202);
    await arrastra([vx + 6, vy + 6], 90, 60, pintaYBorra(TEXTO, LINEA));
    r = await tres();
    ok(
      (r[0]?.w > 210 && !r[1] && r[2]?.size > 24.5 && r[2].color === ROJO) || r,
      `${como}: varios a la vez, al ampliar`,
    );

    await elige();
    const [wx, wy] = P(185, 0);
    await arrastra([wx, wy - 30], 120, 40, pintaYBorra(TEXTO, LINEA));
    r = await tres();
    ok(
      (Math.abs(r[0]?.r ?? 0) > 0.1 && !r[1] && Math.abs(r[2]?.r ?? 0) > 0.1 && r[2].color === ROJO) || r,
      `${como}: varios a la vez, al girar`,
    );

    // Dos arrastres seguidos: el aviso del primero vuelve con el segundo en marcha.
    await listo();
    const uno = borde();
    const dos = [uno[0] + 60, uno[1] + 60];
    await baja(uno);
    await lleva(uno, dos, 4);
    await suelta(dos);
    // Con el dedo, el primer paso de cada arrastre (15) no mueve: así no da un salto.
    const [bx, by] = dedo ? [90, 45] : [120, 60];
    const otra = [uno[0] + by, uno[1] + by]; // donde ha quedado lo agarrado
    await baja(otra);
    await lleva(otra, [otra[0] + 60, otra[1]], 4);
    await suelta([otra[0] + 60, otra[1]]);
    await sleep(900);
    r = await cual(id(1));
    const px = P(1, 0)[0] - P(0, 0)[0];
    ok((Math.abs(r?.x - bx / px) < 4 / px && Math.abs(r.y - by / px) < 4 / px) || [r, px], `${como}: dos arrastres seguidos suman los dos`);
  };

  await a.raton(1440, 900);
  await abre();
  await casos('ratón');
  await a.shot('arrastrar-raton');

  dedo = true;
  await a.size(1180, 820);
  await abre();
  await casos('tableta');
  await a.shot('arrastrar-dedo');

  dedo = false;
  version('base');
  await a.raton(1440, 900);
  await abre();
  await listo();
  await arrastra(borde(), 120, 80, rojo(RECT));
  const color = (await cual(id(1)))?.color;
  await listo();
  await arrastra(borde(), 120, 80, () => quita(id(1)));
  console.log('  en main: el color queda', color, '· lo borrado', (await cual(id(1))) ? 'reaparece' : 'sigue borrado');

  dedo = true;
  version('rama');
  tel = await telefono(a, 390, 844, 'es');
  await abre();
  ok((await a.run(`document.documentElement.dataset.tablet`)) === 'phone', 'se reconoce como teléfono');
  await a.shot('arrastrar-telefono-antes');
  await casos('teléfono');
  await a.shot('arrastrar-telefono');
});
