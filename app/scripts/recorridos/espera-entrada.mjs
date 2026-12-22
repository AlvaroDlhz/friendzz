// El paso de la pantalla de espera a la app: en ordenador y tableta, con la
// animación de entrada; en teléfono, sin ella. El motor se retrasa a propósito,
// con y sin datos que convertir. Dibuja por programa: los tiempos son de más.
// necesita: app/src/components/Updating.svelte app/src/lib/entrance.ts app/src/lib/phone.svelte.ts
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';

const ANDROID = (movil) =>
  `Mozilla/5.0 (Linux; Android 15; Pixel) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 ${movil ? 'Mobile ' : ''}Safari/537.36`;

// Entrega los mensajes del motor más tarde, finge la conversión si se pide y
// apunta en cada imagen qué hay en pantalla.
const VIGILA = `(() => {
  const espera = +(localStorage.getItem('espera') ?? 0);
  const convierte = localStorage.getItem('convierte') === 'si';
  const Real = window.Worker;
  const visto = (window.__visto = []);
  let t0 = null;
  const mira = () => {
    const status = document.querySelector('main [role=status][aria-atomic]');
    const telon = document.querySelector('body > canvas[aria-hidden]');
    const app = document.querySelector('.shell');
    visto.push({
      ms: Math.round(performance.now() - t0),
      espera: !!status,
      app: !!app,
      telon: telon ? +getComputedStyle(telon).opacity : null,
      vela: +getComputedStyle(document.querySelector('.frame') ?? document.body).opacity,
    });
    requestAnimationFrame(mira);
  };
  window.Worker = class extends Real {
    constructor(...args) {
      super(...args);
      if (t0 === null) { t0 = performance.now(); window.__t0 = t0; mira(); }
    }
    set onmessage(handler) {
      if (convierte)
        for (let i = 0; i <= 10; i++)
          setTimeout(() => handler({ data: { kind: 'event', data: JSON.stringify({ type: 'updating', done: i * 100, total: 1000 }) } }), 100 + (i * (espera - 600)) / 10);
      super.onmessage = (e) => {
        const falta = t0 + espera - performance.now();
        if (falta > 0) setTimeout(() => handler(e), falta);
        else handler(e);
      };
    }
  };
})()`;

await recorrido(async ({ a }) => {
  await a.send('Page.addScriptToEvaluateOnNewDocument', { source: VIGILA });
  const van = () => a.run('performance.now() - window.__t0');
  const cabe = () =>
    a.run(`(() => {
      const all = [...document.querySelectorAll('main [role=status] > *, main .spinner, main .bar, main .count')];
      if (!all.length) return 'no hay nada';
      if (document.documentElement.scrollWidth > innerWidth) return 'se desplaza a lo ancho';
      const mal = all.filter((e) => { const r = e.getBoundingClientRect(); return r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > innerHeight; });
      return mal.length ? mal.map((e) => e.className + e.innerText) : true;
    })()`);

  const pasa = async (nombre, aspecto, convierte) => {
    const que = `${nombre}${convierte ? ', con datos que convertir' : ''}`;
    const foto = `${nombre}${convierte ? '-convierte' : ''}`;
    await a.go(`${a.origin}/vacia`);
    await a.run(`localStorage.setItem('espera', '4500'); localStorage.setItem('convierte', '${convierte ? 'si' : 'no'}')`);
    await a.go(`${a.origin}/`);
    await until('que arranque el motor', () => a.run('!!window.__t0'), 30);
    await sleep(Math.max(0, 3300 - (await van())));
    const texto = await a.run(`document.querySelector('main [role=status]')?.innerText ?? ''`);
    ok((convierte ? /Estamos preparando tus datos/ : /^Preparando friendzz…$/).test(texto) || texto, `${que}: se explica la espera`);
    ok(await cabe(), `${que}: la espera cabe`);
    const es = await a.run(`({ phone: 'phone', columns: 'tableta', drawers: 'tableta' })[document.documentElement.dataset.tablet] ?? 'escritorio'`);
    ok(es === aspecto || es, `${que}: aspecto ${aspecto}`);
    if (convierte)
      ok(
        await a.run(`(() => {
          const [barra, texto] = ['.bar', '[role=status]'].map((q) => document.querySelector('main ' + q).getBoundingClientRect().width);
          return barra <= texto + 1 || [barra, texto];
        })()`),
        `${que}: la barra no es más ancha que el texto`,
      );
    await a.shot(`${foto}-1-espera`);
    await until('que entre la app', () => a.run(`!!document.querySelector('.shell')`), 60);
    for (let i = 2; i < 6; i++) await a.shot(`${foto}-${i}-paso`);
    await until('que acabe la entrada', () => a.run(`(() => { const v = window.__visto.at(-1); return v.app && v.telon === null && v.vela === 1; })()`), 15);
    await sleep(900);
    await a.shot(`${foto}-6-app`);

    const visto = await a.run('window.__visto');
    const entra = visto.findIndex((v) => v.app);
    const conTelon = visto.filter((v) => v.telon !== null);
    const cuenta = { espera: visto.find((v) => v.espera)?.ms, entra: visto[entra].ms, telon: conTelon.length, acaba: conTelon.at(-1)?.ms };
    console.log(`  ${que}:`, JSON.stringify(cuenta));
    ok(!visto.some((v) => v.espera && (v.app || v.telon !== null)) || cuenta, `${que}: la espera no se mezcla con lo siguiente`);
    ok(visto.slice(visto.findIndex((v) => v.espera)).every((v) => v.espera || v.app) || cuenta, `${que}: no hay un hueco vacío entre medias`);
    ok(!visto.slice(entra).some((v) => v.espera) || cuenta, `${que}: la espera no vuelve`);
    if (aspecto === 'phone') return ok(conTelon.length === 0 || cuenta, `${que}: entra directa, sin animación`);
    ok(visto[entra].telon === 1 || visto[entra], `${que}: la app no asoma antes de la animación`);
    ok(visto.some((v) => v.telon === 1 && v.vela === 0) || cuenta, `${que}: la animación llega a verse`);
    // Con el telón puesto y la app debajo, solo se destapa al final y de una vez.
    const quita = visto.findIndex((v, i) => i > entra && v.telon === null);
    ok(visto.slice(quita).every((v) => v.telon === null && v.vela === 1) || cuenta, `${que}: y no se repite`);
  };

  for (const convierte of [false, true]) {
    for (const [w, h] of [[1024, 768], [1440, 900], [1920, 1080]]) {
      await a.raton(w, h);
      await pasa(`ordenador-${w}`, 'escritorio', convierte);
    }
    for (const [w, h, aspecto] of [[1180, 820, 'tableta'], [820, 1180, 'tableta'], [390, 844, 'phone'], [844, 390, 'phone'], [360, 640, 'phone']]) {
      await a.send('Emulation.setUserAgentOverride', { userAgent: ANDROID(aspecto === 'phone'), acceptLanguage: 'es-ES' });
      await a.size(w, h);
      await pasa(`${aspecto === 'phone' ? 'telefono' : 'tableta'}-${w}`, aspecto, convierte);
    }
    await a.send('Emulation.setUserAgentOverride', { userAgent: ANDROID(false).replace(/\(Linux.*?\)/, '(X11; Linux x86_64)'), acceptLanguage: 'es-ES' });
  }
}, { anima: true });
