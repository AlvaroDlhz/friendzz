// El tablero con el dedo y con lápiz, mientras Leo cambia lo mismo a la vez.
// necesita: app/src/lib/tablet.svelte.ts
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';

await recorrido(async ({ a, leo, T }) => {
  const items = async () =>
    (await leo.call('board', T))
      .filter((x) => !x.deleted && x.data)
      .map((x) => ({ id: x.id, ...JSON.parse(x.data) }));
  const put = (...it) =>
    leo.call('boardPut', { ...T, items: it.map(({ id, ...x }) => ({ id, data: JSON.stringify(x) })) });
  const del = (ids) => leo.call('boardDel', { ...T, ids });
  const cual = async (id) => (await items()).find((x) => x.id === id);
  const esp = (f, t = 6) =>
    until('x', f, t).then(
      () => true,
      () => false,
    );
  await a.size(1180, 820);
  await a.run(
    `localStorage.removeItem('friendzz.tablero.lapiz');localStorage.removeItem('friendzz.tablero.barra')`,
  );
  await a.load();
  await a.tap(a.boton('/^Prueba/')).catch(() => {});
  await sleep(600);
  // Las pestañas salen cuando el canal ha cargado.
  const pestaña = `([...document.querySelectorAll('.chat header .tabs button')].find(b=>/Tablero/.test(b.title+b.innerText)))`;
  await until('la pestaña del tablero', () => a.at(pestaña));
  await a.tap(pestaña);
  await sleep(1200);
  // Lo que recibe la página, para saber qué pasó si un toque no hace nada.
  await a.run(`(() => {
    window.__toques = [];
    for (const type of ['pointerdown', 'pointerup', 'pointercancel', 'touchstart', 'touchend', 'touchcancel', 'click'])
      addEventListener(type, (e) => {
        const on = e.target.closest?.('button')?.title ?? e.target.nodeName;
        window.__toques.push(Math.round(performance.now()) + ' ' + type + ' ' + on);
        if (window.__toques.length > 14) window.__toques.shift();
      }, true);
  })()`);
  /** Toca una herramienta de la barra y comprueba que queda elegida. */
  const tool = async (re) => {
    await a.tap(
      `([...document.querySelectorAll('.board .toolbar button')].find(b=>${re}.test((b.title||'')+(b.ariaLabel||''))))`,
    );
    const chosen = `(()=>{const b=document.querySelector('.board .tools .on');return !!b&&${re}.test((b.title||'')+(b.ariaLabel||''))})()`;
    if (!(await a.run(chosen)))
      ok(
        { elegida: await activa(), recibido: await a.run('window.__toques') },
        `tocar ${re} en la barra la elige`,
      );
  };
  const activa = () => a.run(`document.querySelector('.board .tools .on')?.ariaLabel`);
  const zoom = async () =>
    await a.run(`+document.querySelector('.corner .zoom').innerText.replace('%','')/100`);
  const mv = async (pts) => {
    await a.T('touchMove', pts);
    await sleep(20);
  };
  const linea = async (x1, y1, x2, y2, id = 0, n = 8, otros = []) => {
    for (let i = 1; i <= n; i++)
      await mv([[x1 + ((x2 - x1) * i) / n, y1 + ((y2 - y1) * i) / n, id], ...otros]);
  };
  // Tablero limpio y con posiciones conocidas.
  const limpio = async () => {
    const i = (await items()).map((x) => x.id);
    if (i.length) await del(i);
    await sleep(500);
  };
  const id = (n) => n.toString(16).padStart(32, 'a');
  const base = { color: '#9fd0ab', size: 4 };
  await limpio();
  await put(
    { id: id(1), t: 'rect', x: 0, y: 0, w: 200, h: 120, ...base, z: 1 },
    { id: id(2), t: 'line', x: 0, y: 250, w: 200, h: 0, ...base, z: 2 },
  );
  await sleep(900);
  await a.tap('.corner .zoom');
  await sleep(300);
  // Dónde cae el tablero en la pantalla: se dibuja un rectángulo y se compara.
  await tool('/Rectángulo/');
  await a.swipe(60, 600, 160, 700, 8);
  await sleep(900);
  let k = (await items()).find((x) => x.t === 'rect' && x.id !== id(1));
  const z = await zoom();
  const cx = 60 - k.x * z,
    cy = 600 - k.y * z;
  const P = (x, y) => [x * z + cx, y * z + cy];
  await del([k.id]);
  await sleep(600);
  console.log('  zoom', z, 'origen', Math.round(cx), Math.round(cy));

  const n = async () => (await items()).length;
  const pide = async (re) => {
    await tool('/Seleccionar/');
    await tool(re);
  };
  let c, t;
  console.log('Soltar sobre la barra y cambiar de modo');
  await pide('/^Texto|Texto \\(/');
  const b = await a.at(
    `([...document.querySelectorAll('.board .toolbar button')].find(b=>/Lápiz|libre/.test(b.title)))`,
  );
  await a.T('touchStart', [[600, 300]]);
  await linea(600, 300, b[0], b[1]);
  await a.T('touchEnd', []);
  await sleep(500);
  await tool('/Lápiz|libre/');
  c = await n();
  await a.swipe(100, 150, 300, 160);
  ok(
    await esp(async () => (await n()) === c + 1),
    'tras soltar Texto sobre la barra, un dedo sigue dibujando',
  );
  c = await n();
  await a.T('touchStart', [[100, 180]]);
  await linea(100, 180, 250, 190);
  await a.send('Emulation.setTouchEmulationEnabled', { enabled: false });
  await sleep(500);
  const esc = await a.run(`document.documentElement.dataset.tablet??'escritorio'`);
  await a.size(1180, 820);
  await sleep(400);
  ok(
    await esp(async () => (await n()) === c + 1),
    `cambiar de modo (${esc}) con el dedo apoyado conserva el trazo`,
  );
  await tool('/Lápiz|libre/');
  c = await n();
  await a.swipe(100, 220, 300, 230);
  ok(await esp(async () => (await n()) === c + 1), 'y el siguiente dedo dibuja');
  // Un trazo soltado en plena carrera y, enseguida, un toque en la barra. Si el
  // lienzo no se queda con el movimiento del dedo (`drags`), Chrome 158 calcula una
  // inercia que se come el toque.
  const antesDe = (await items()).map((x) => x.id);
  await a.T('touchStart', [[100, 480]]);
  await linea(100, 480, 450, 500);
  await a.T('touchEnd', []);
  await sleep(100);
  await a.tap(
    `([...document.querySelectorAll('.board .toolbar button')].find(b=>/Rectángulo/.test(b.title)))`,
  );
  ok(
    /Rect/.test(await activa()) || `sigue elegida: ${await activa()}`,
    'el toque que sigue a un trazo rápido llega',
  );
  await sleep(1500);
  await del((await items()).map((x) => x.id).filter((i) => !antesDe.includes(i)));
  await tool('/Lápiz|libre/');
  await a.shot('tablero-2');
  console.log('Roces y zoom con dos dedos');
  c = await n();
  await a.T('touchStart', [[100, 250, 0]]);
  await linea(100, 250, 200, 260, 0);
  await a.T('touchStart', [
    [200, 260, 0],
    [700, 500, 1],
  ]);
  await linea(200, 260, 400, 270, 0, 8, [[700, 500, 1]]);
  await a.T('touchEnd', []);
  await sleep(900);
  t = (await items()).sort((x, y) => x.z - y.z).at(-1);
  ok(
    ((await n()) === c + 1 && t.w * z > 280) || [(await n()) - c, t.w * z],
    'un roce no borra el trazo, que sigue hasta el final',
  );
  c = await n();
  const z0 = await zoom();
  await a.T('touchStart', [[500, 200, 0]]);
  await mv([[506, 200, 0]]);
  await a.T('touchStart', [
    [506, 200, 0],
    [600, 200, 1],
  ]);
  for (let i = 1; i <= 8; i++)
    await mv([
      [506 - 5 * i, 200, 0],
      [600 + 5 * i, 200, 1],
    ]);
  await a.T('touchEnd', []);
  await sleep(800);
  ok(
    ((await n()) === c && (await zoom()) > z0 * 1.3) || [(await n()) - c, await zoom()],
    'dos dedos casi a la vez siguen siendo zoom y no dejan trazo',
  );
  await a.tap('.corner .zoom');
  await sleep(300);
  const z2 = await zoom();
  // Recolocar: tras el zoom, se vuelve a medir con el rectángulo de siempre.
  const mide = async () => {
    await tool('/Rectángulo/');
    await a.swipe(60, 600, 160, 700, 8);
    await sleep(900);
    const r = (await items())
      .filter((x) => x.t === 'rect' && x.id !== id(1))
      .sort((x, y) => x.z - y.z)
      .at(-1);
    const q = await zoom();
    const o = [60 - r.x * q, 600 - r.y * q];
    await del([r.id]);
    await sleep(500);
    return (x, y) => [x * q + o[0], y * q + o[1]];
  };
  let Q = await mide();
  await put({ id: id(3), t: 'line', x: 0, y: -200, w: 200, h: 0, ...base, z: 9 });
  await sleep(700);
  await pide('/Borrador|Goma/');
  let e1 = Q(-40, -200),
    e2 = Q(240, -200);
  await a.T('touchStart', [[...e1, 0]]);
  await linea(...e1, ...e2, 0, 20);
  await a.T('touchStart', [
    [...e2, 0],
    [700, 600, 1],
  ]);
  await sleep(60);
  await a.T('touchEnd', []);
  await sleep(1200);
  ok(!(await cual(id(3))), 'un roce no deshace lo borrado');
  await sleep(500);
  await a.tap(a.boton('/^Deshacer/'));
  ok(await esp(async () => !!(await cual(id(3)))), 'y se puede deshacer');
  await a.shot('tablero-3');
  console.log('Borrar mientras otra persona cambia lo mismo');
  await pide('/Borrador|Goma/');
  const m = Q(0, 60);
  await a.T('touchStart', [[...m, 0]]);
  await sleep(1200);
  const cortado = !(await cual(id(1))) || (await cual(id(1))).t !== 'rect' || (await n());
  await put({ ...(await items()).find((x) => x.id === id(2)), id: id(2), color: '#ff0000' });
  await sleep(1200);
  await a.T('touchStart', [
    [...m, 0],
    [m[0] + 90, m[1], 1],
  ]);
  await sleep(100);
  await a.T('touchEnd', []);
  ok(
    await esp(async () => {
      const r = await cual(id(1));
      return r?.t === 'rect' && r.w === 200;
    }),
    'al dejar el borrado, lo mío vuelve también para los demás',
  );
  ok((await cual(id(2)))?.color === '#ff0000', 'y lo que cambió otra persona se queda');
  await pide('/Borrador|Goma/');
  await a.T('touchStart', [[...m, 0]]);
  await sleep(1200);
  await put({ id: id(1), t: 'rect', x: 0, y: 0, w: 200, h: 120, ...base, color: '#0000ff', z: 1 });
  await sleep(1500);
  await a.T('touchStart', [
    [...m, 0],
    [m[0] + 90, m[1], 1],
  ]);
  await sleep(100);
  await a.T('touchEnd', []);
  await sleep(1500);
  const az = await cual(id(1));
  ok(az?.color === '#0000ff' || az, 'si otra persona cambió lo mismo que yo borraba, gana lo suyo');
  await a.shot('tablero-4');
  console.log('La barra se mueve de orilla');
  ok(
    (await a.run(`getComputedStyle(document.querySelector('.board .grip')).touchAction`)) === 'none',
    'el asa no cede el gesto al navegador',
  );
  const g = await a.at('.board .grip');
  const ed = () => a.run(`document.querySelector('.board').dataset.bar`);
  const antes = await ed();
  await a.swipe(...g, 590, 90, 14);
  ok(
    (await ed()) === 'top' || [antes, await ed()],
    `arrastrar el asa con el dedo cambia de orilla (${antes})`,
  );
  const g2 = await a.at('.board .grip');
  await a.swipe(...g2, 590, 800, 14);
  ok((await ed()) === 'bottom', 'y vuelve abajo');
  await a.shot('tablero-5');
  console.log('Mover y estirar con el dedo');
  Q = await mide();
  await tool('/Seleccionar/');
  const q0 = await cual(id(1));
  let r = Q(50, 1);
  await a.T('touchStart', [[...r]]);
  await mv([[r[0] + 4, r[1] + 3]]);
  await mv([[r[0] + 6, r[1] + 5]]);
  await mv([[r[0] + 3, r[1] + 6]]);
  await a.T('touchEnd', []);
  await sleep(900);
  let q1 = await cual(id(1));
  ok(q1.x === q0.x && q1.y === q0.y, 'un toque tembloroso no mueve el dibujo');
  const zz = await zoom();
  await a.swipe(...r, r[0] + 80, r[1] + 40, 16);
  await sleep(900);
  q1 = await cual(id(1));
  const dx = (q1.x - q0.x) * zz;
  ok((dx > 60 && dx <= 81) || dx, `arrastrar de verdad sí lo mueve (${Math.round(dx)} de 80)`);
  const li0 = await cual(id(2));
  await a.tap(Q(0, 650));
  await a.tap(Q(100, 250));
  await sleep(300);
  const pt = Q(200, 250);
  const f = [pt[0] + 4, pt[1] + 13];
  await a.T('touchStart', [[...f]]);
  await linea(...f, f[0] + 16, f[1], 0, 4);
  await a.T('touchEnd', []);
  await sleep(900);
  const li = await cual(id(2));
  ok(
    (Math.abs(li.h * zz) < 2 && li.w >= li0.w && (li.w - li0.w) * zz <= 17) || [li0, li],
    `la punta de la línea no salta al agarrarla (alto ${Math.round(li.h * zz)}, +${Math.round((li.w - li0.w) * zz)})`,
  );
  await a.shot('tablero-6');
  console.log('Girar la pantalla a medio trazo');
  await tool('/Lápiz|libre/');
  c = await n();
  await a.T('touchStart', [[300, 150]]);
  await linea(300, 150, 420, 160);
  await a.send('Emulation.setDeviceMetricsOverride', {
    width: 820,
    height: 1180,
    screenWidth: 820,
    screenHeight: 1180,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await sleep(400);
  await mv([[600, 700]]);
  await mv([[620, 720]]);
  await a.T('touchEnd', []);
  await sleep(900);
  t = (await items()).sort((x, y) => x.z - y.z).at(-1);
  ok(
    ((await n()) === c + 1 && t.w * zz < 130 && t.h * zz < 30) || [(await n()) - c, t.w * zz, t.h * zz],
    `girar a medio trazo lo cierra sin tramo falso (${Math.round(t.w * zz)}×${Math.round(t.h * zz)})`,
  );
  await a.size(1180, 820);
  await sleep(300);
  await a.shot('tablero-7');
  console.log('Lápiz y palma a la vez');
  const mm = (type, x, y, bt) =>
    a.send('Input.dispatchMouseEvent', {
      type,
      x,
      y,
      button: 'left',
      buttons: bt,
      clickCount: 1,
      pointerType: 'pen',
    });
  await tool('/Lápiz|libre/');
  await a.pen([
    [200, 300],
    [230, 310],
    [260, 300],
  ]);
  await sleep(900);
  const h0 = await activa();
  c = await n();
  await mm('mousePressed', 300, 350, 1);
  await mm('mouseMoved', 330, 360, 1);
  const bt = await a.at(
    `([...document.querySelectorAll('.board .toolbar button')].find(b=>/Rectángulo/.test(b.title)))`,
  );
  await a.T('touchStart', [[...bt, 3]]);
  await sleep(50);
  await a.T('touchEnd', []);
  await mm('mouseMoved', 400, 350, 1);
  await mm('mouseReleased', 400, 350, 0);
  const h1 = await activa();
  ok(h0 === h1 || [h0, h1], 'con el lápiz apoyado, la palma no cambia de herramienta');
  ok(await esp(async () => (await n()) === c + 1), 'y el trazo del lápiz se guarda');
  await sleep(700);
  await tool('/Rectángulo/');
  ok(/Rect/.test(await activa()), 'medio segundo después, el dedo vuelve a pulsar la barra');
  await a.pen([[bt[0], bt[1]]]);
  await tool('/Lápiz|libre/');

  await a.shot('tablero-fin');
});
