// «Reintentar» mientras se ponen al día los datos: no sale si el motor avanza,
// aunque sea despacio, y sí si se para. Los avisos del motor son fingidos.
// necesita: app/src/components/Updating.svelte
// partes: ordenador tableta telefono
// anterior: sin-motor
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';

const { PARTE = 'ordenador' } = process.env;
/** Cuándo llega cada aviso, en segundos, con lo hecho y el total: primero, el motor se prepara sin cifras. */
const AVISOS = [[0.1, 0, 0], [70, 300, 1000], [115, 600, 1000]];
const REINTENTAR = `[...document.querySelectorAll('main [role=status] button')].find((b) => b.innerText === 'Reintentar')`;

// El motor de verdad arranca, pero no se le deja decir que está listo hasta que toque.
const FINGE = `(() => {
  const Real = window.Worker;
  window.Worker = class extends Real {
    set onmessage(handler) {
      window.__t0 ??= performance.now();
      const avisa = (done, total = 1000) => handler({ data: { kind: 'event', data: JSON.stringify({ type: 'updating', done, total }) } });
      for (const [s, ...va] of ${JSON.stringify(AVISOS)}) setTimeout(() => avisa(...va), s * 1000);
      window.avisa = avisa;
      const cola = [];
      let abierto = false;
      window.abre = () => { abierto = true; cola.splice(0).forEach(handler); };
      super.onmessage = (e) => (abierto ? handler(e) : cola.push(e));
    }
  };
})()`;

await recorrido(async ({ a }) => {
  const movil = { tableta: '', telefono: 'Mobile ' }[PARTE];
  if (movil !== undefined)
    await a.send('Emulation.setUserAgentOverride', {
      userAgent: `Mozilla/5.0 (Linux; Android 15; Pixel) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 ${movil}Safari/537.36`,
      acceptLanguage: 'es-ES',
    });
  const medidas = {
    ordenador: [[1440, 900], [1024, 768], [1280, 800], [1920, 1080]],
    tableta: [[1180, 820], [820, 1180]],
    telefono: [[390, 844], [360, 640], [844, 390]],
  }[PARTE];
  const pon = ([w, h]) => (movil === undefined ? a.raton(w, h) : a.size(w, h));
  await pon(medidas[0]);
  await a.send('Page.addScriptToEvaluateOnNewDocument', { source: FINGE });
  await a.go(`${a.origin}/vacia`);
  await a.go(`${a.origin}/`);
  await until('que arranque el motor', () => a.run('!!window.__t0'), 30);
  const van = async () => (await a.run('performance.now() - window.__t0')) / 1000;

  // Setenta segundos preparándose y 45 entre avisos: va despacio, pero va.
  let salio = null;
  while ((await van()) < 170) {
    if (await a.run(`!!${REINTENTAR}`)) { salio = await van(); break; }
    await sleep(500);
  }
  ok(salio === null || salio, 'mientras avanza no ofrece reintentar, aunque vaya muy despacio');
  const texto = await a.run(`document.querySelector('main [role=status]').innerText`);
  ok(/Estamos preparando tus datos/.test(texto) || texto, 'y cuenta qué está haciendo');

  // Parado: el último aviso fue a los 115 s.
  ok(await a.hay(`!!${REINTENTAR}`, 15), 'si se para un minuto, sí');
  salio = await van();
  ok((salio > 174 && salio < 179) || salio, 'al minuto justo del último aviso');
  await sleep(1200);
  for (const [w, h] of medidas) {
    await pon([w, h]);
    ok(
      await a.run(`(() => {
        const mal = [...document.querySelectorAll('main h1, main p, main .bar, main button')].filter((e) => {
          const r = e.getBoundingClientRect();
          return r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > innerHeight;
        });
        return (document.documentElement.scrollWidth <= innerWidth && !mal.length) || mal.map((e) => e.innerText || e.className);
      })()`),
      `cabe a ${w}×${h}`,
    );
    await a.shot(`${PARTE}-parado-${w}x${h}`);
  }
  await pon(medidas[0]);

  // Vuelve a avanzar: se quita solo. Y al terminar, abre.
  await a.run('avisa(800)');
  ok(await a.hay(`!${REINTENTAR}`, 3), 'si vuelve a avanzar, se quita');
  await a.run('abre()');
  ok(await a.hay(`!!document.querySelector('.shell')`, 30), 'y al terminar, abre');
});
