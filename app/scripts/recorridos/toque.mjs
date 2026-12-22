// Averigua por qué un toque en la barra, tras arrastrar, se queda sin `click`.
import { ok, recorrido, sleep } from './comun/recorrido.mjs';

// Va antes que la app: ve cada suceso aunque ella lo anule después.
const TESTIGO = `(() => {
  const log = (window.__log = []);
  for (const type of ['pointerdown', 'pointerup', 'pointercancel', 'touchstart', 'touchend', 'touchcancel', 'contextmenu', 'click'])
    window.addEventListener(type, (e) => {
      const it = { type, on: e.target.closest?.('button,[data-b]')?.title || e.target.nodeName, n: e.touches?.length, detail: e.detail };
      log.push(it);
      setTimeout(() => (it.anulado = e.defaultPrevented), 0);
    }, { capture: true, passive: true });
})()`;
const HTML = (accion) => `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">
<style>body{margin:0}#c{position:fixed;inset:0;background:#222;touch-action:${accion}}button{position:fixed;left:560px;top:740px;width:60px;height:48px;touch-action:manipulation}</style>
<div id="c" data-b title="lienzo"></div><button title="boton">x</button>`;

await recorrido(async ({ a }) => {
  const mv = async (p) => {
    await a.T('touchMove', [p]);
    await sleep(20);
  };
  const arrastra = async (de, hasta, quieto) => {
    await a.T('touchStart', [de]);
    for (let i = 1; i <= 8; i++)
      await mv([de[0] + ((hasta[0] - de[0]) * i) / 8, de[1] + ((hasta[1] - de[1]) * i) / 8]);
    if (quieto) {
      await sleep(quieto);
      await mv([hasta[0], hasta[1]]);
    }
    await a.T('touchEnd', []);
  };
  const toca = async (p) => {
    await a.run('__log.length=0');
    await a.T('touchStart', [p]);
    await sleep(40);
    await a.T('touchEnd', []);
    await sleep(450);
    return a.run('__log');
  };
  const tabla = async (nombre, de, hasta, boton, espera, quieto, veces = 4) => {
    let clics = 0,
      anulados = 0,
      ejemplo;
    for (let i = 0; i < veces; i++) {
      await sleep(1500);
      await arrastra(de, hasta, quieto);
      await sleep(espera);
      const log = await toca(boton);
      const c = log.filter((x) => x.type === 'click');
      if (c.length) clics++;
      else ejemplo = log;
      if (log.some((x) => x.type !== 'contextmenu' && x.anulado)) anulados++;
    }
    console.log(
      `  ${nombre} · espera ${espera} · quieto ${quieto}: click ${clics}/${veces}, algo anulado ${anulados}/${veces}`,
      ejemplo ? JSON.stringify(ejemplo) : '',
    );
    return clics;
  };
  const ESPERAS = [0, 200, 500, 800, 1500];

  console.log('Página vacía, sin friendzz');
  await a.size(1180, 820);
  for (const accion of ['none', 'auto']) {
    await a.go(`${a.origin}/vacia`);
    await a.run(`document.open();document.write(${JSON.stringify(HTML(accion))});document.close()`);
    await a.run(TESTIGO);
    await sleep(500);
    for (const e of ESPERAS)
      await tabla(`vacía ${accion}, soltar sobre el botón`, [600, 300], [590, 764], [590, 764], e, 0);
    await tabla(`vacía ${accion}, soltar sobre el botón`, [600, 300], [590, 764], [590, 764], 500, 300);
    await tabla(`vacía ${accion}, soltar lejos`, [600, 300], [300, 400], [590, 764], 500, 0);
  }

  console.log('Página vacía, quedándose con el movimiento');
  await a.go(`${a.origin}/vacia`);
  await a.run(`document.open();document.write(${JSON.stringify(HTML('none'))});document.close()`);
  await a.run(TESTIGO);
  await a.run(
    `document.querySelector('#c').addEventListener('touchmove', (e) => e.preventDefault(), { passive: false })`,
  );
  await sleep(500);
  for (const e of [0, 200, 500]) await tabla('vacía con arreglo', [600, 300], [590, 764], [590, 764], e, 0);

  console.log('La app');
  await a.send('Page.addScriptToEvaluateOnNewDocument', { source: TESTIGO });
  await a.load();
  await a.tap(a.boton('/^Prueba/')).catch(() => {});
  await sleep(600);
  await a.tap(
    `([...document.querySelectorAll('.chat header .tabs button')].find(b=>/Tablero/.test(b.title+b.innerText)))`,
  );
  await sleep(1500);
  const en = (re) =>
    a.at(`([...document.querySelectorAll('.board .toolbar button')].find(b=>${re}.test(b.title)))`);
  const lapiz = await en('/Lápiz/'),
    mano = await en('/Seleccionar/');
  const bien = async (...x) => {
    const c = await tabla(...x);
    ok(c === 4 || c, `${x[0]}, a los ${x[4]} ms: el toque llega`);
  };
  for (const e of ESPERAS) await bien('app, soltar sobre Lápiz', [600, 300], lapiz, lapiz, e, 0);
  await bien('app, soltar sobre Lápiz y tocar Seleccionar', [600, 300], lapiz, mano, 200, 0);
  await bien('app, trazo rápido en el lienzo', [200, 150], [900, 500], lapiz, 200, 0);
  const asa = await a.at('.board .grip');
  await bien('app, mover la barra y tocar', asa, [asa[0] + 4, asa[1] - 60], lapiz, 200, 0);
  ok(true, 'el experimento llega al final');
});
