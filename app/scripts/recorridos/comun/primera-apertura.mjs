// La primera apertura tras actualizar: un perfil inventado, con miles de
// mensajes, creado con la versión de main. La nueva convierte sus datos y lo
// cuenta. Lo usan `progreso.mjs` (cómo se ve) y `progreso-recarga.mjs` (recargar
// varias veces a medias) y `progreso-cierre.mjs` (cerrar la pestaña y el
// navegador a medias, y reintentar con el motor parado): sigue donde iba y no se
// pierde nada.
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { ok, recorrido, sleep, until } from './recorrido.mjs';
import { launch, openTab } from './chrome.mjs';

const [rama, base, salida] = process.argv.slice(2).map((p) => resolve(p));

// Apunta, desde que se abre la página, qué se ve y cuándo cambia.
const WATCH = `(() => {
  // Lo que avisa el motor, tal como llega a la página.
  const told = (window.__told = []);
  const Real = window.Worker;
  const modo = localStorage.getItem('prueba');
  /** Apunta lo visto en esta apertura, recarga y deja dicho qué toca en la siguiente. */
  let yendo = false;
  const recarga = (luego) => {
    if (yendo) return;
    yendo = true;
    const vueltas = JSON.parse(localStorage.getItem('vueltas') ?? '[]');
    vueltas.push({ modo, error: window.__seen.some((s) => s.bad), told });
    localStorage.setItem('vueltas', JSON.stringify(vueltas));
    localStorage.setItem('prueba', luego);
    location.reload();
  };
  // Antes del primer aviso, y otra vez nada más recargar.
  if (location.pathname === '/' && modo === 'pronto') setTimeout(() => recarga('aviso'), 120);
  if (location.pathname === '/' && modo === 'seguida') setTimeout(() => recarga('final'), 300);
  window.Worker = class extends Real {
    // En las máquinas de GitHub se convierte en dos segundos: para ver la
    // pantalla, los avisos del motor se entregan espaciados. Son los suyos.
    set onmessage(handler) {
      if (modo !== 'despacio') return void (super.onmessage = handler);
      let turn = Promise.resolve();
      super.onmessage = (e) => {
        turn = turn.then(async () => {
          handler(e);
          if (e.data.kind === 'event' && e.data.data.includes('"updating"')) await new Promise((ok) => setTimeout(ok, 800));
        });
      };
    }
    constructor(...args) {
      super(...args);
      this.addEventListener('message', ({ data }) => {
        if (data.kind === 'ready') told.push({ ms: Math.round(performance.now()), ready: true });
        if (data.kind === 'event' && data.data.includes('"updating"'))
{
          const step = JSON.parse(data.data);
          told.push({ ms: Math.round(performance.now()), ...step });
          const { done, total } = step;
          if (modo === 'aviso') recarga('medio');
          if (modo === 'medio' && done >= 5500) recarga('seguida');
          if (modo === 'remate' && total > 0 && done >= total) recarga('entera');
          if (modo === 'final' && total > 0 && total - done <= 600) recarga('entera');
        }
      });
    }
  };
  const seen = (window.__seen = []);
  setInterval(() => {
    const bar = document.querySelector('[role=progressbar]');
    const now = {
      text: document.querySelector('main [role=status]')?.innerText.replace(/\\s+/g, ' ').trim() ?? null,
      count: bar?.parentElement.innerText.trim() ?? null,
      part: bar ? +(/[\\d.]+/.exec(bar.firstElementChild.style.transform)?.[0] ?? -1) : null,
      spoken: bar?.getAttribute('aria-valuenow') ?? null,
      app: !!document.querySelector('.shell'),
      bad: /No se pudo iniciar/.test(document.body?.innerText ?? ''),
    };
    const key = JSON.stringify(now);
    if (key !== window.__key) { window.__key = key; seen.push({ ms: Math.round(performance.now()), ...now }); }
  }, 30);
})()`;

export const primeraApertura = ({ MANY, cortes, cierres, relevo }) => recorrido(async ({ a: suya, version, atasca }) => {
  let a = suya;
  const url = `http://lleno.localhost:${a.port}`;
  const seen = () => a.run('window.__seen');
  // Abierta y ya apuntada en `__seen`, que se mira cada 30 ms.
  const opened = () =>
    until('que se abra la app', () => a.run(`!!document.querySelector('.shell') && (!window.__seen || !!window.__seen.at(-1)?.app)`), 240);

  /** El motor de una versión, sin interfaz: se le habla con `order`. */
  const motor = async (name, dist) => {
    version(name);
    await a.go(`${url}/vacia`);
    await sleep(1500);
    const worker = readdirSync(join(dist, 'assets')).find((f) => /^worker-.*\.js$/.test(f));
  await a.run(`new Promise((ok, no) => {
    const w = new Worker('/assets/${worker}', { type: 'module', name: 'public' });
    const waiting = new Map();
    let next = 1;
    window.order = (cmd, args = {}) => new Promise((ok, no) => {
      waiting.set(next, [ok, no]);
      w.postMessage({ kind: 'call', id: next++, cmd, args });
    });
    w.onmessage = ({ data }) => {
      if (data.kind === 'ready') ok();
      if (data.kind === 'failed') no(new Error(data.error));
      if (data.kind !== 'result') return;
      const [good, bad] = waiting.get(data.id);
      waiting.delete(data.id);
      data.ok ? good(JSON.parse(data.value)) : bad(new Error(data.error));
    };
  })`);
  };
  /** Todo el canal, del último mensaje al primero, con lo que cambia de cada uno. */
  const leer = () => a.run(`(async () => {
    const server = (await order('servers')).find((s) => s.name === 'Montaña').id;
    const at = { chat: server, channel: (await order('channels', { server }))[0].id };
    const out = new Map();
    for (let before; ; ) {
      const page = await order('messages', { ...at, before, limit: 200 });
      const fresh = page.filter((m) => !out.has(m.id));
      if (!fresh.length) break;
      for (const m of fresh) out.set(m.id, JSON.stringify([m.id, m.ts, m.text, m.edited ?? null, m.deleted ?? null, m.reactions ?? null, m.thread ?? null]));
      before = Math.min(...fresh.map((m) => m.ts));
    }
    const all = [...out.values()].sort();
    const sum = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(all.join('\\n')));
    const has = (text) => all.filter((m) => JSON.parse(m)[2] === text).length;
    return {
      total: all.length,
      huella: [...new Uint8Array(sum)].map((b) => b.toString(16).padStart(2, '0')).join('').slice(0, 16),
      editados: has('Ya corregido'), sinCorregir: has('Con una errata'), borrados: has('Para borrar'),
      muestra: all.filter((m) => /corregido|reacción/.test(m)),
    };
  })()`);

  // Para cerrar el navegador entero hace falta uno propio, que se vuelva a abrir con lo suyo.
  let chrome;
  const navegador = async (dir) => {
    chrome = await launch(dir);
    await pestana();
  };
  const pestana = async () => {
    const tab = await openTab(chrome, `${url}/vacia`, salida);
    await tab.send('Page.addScriptToEvaluateOnNewDocument', { source: `localStorage.setItem('friendzz.idioma', 'es')` });
    a = {
      ...tab,
      port: suya.port,
      go: async (to) => {
        await tab.send('Page.navigate', { url: to });
        await until(`que cargue ${to}`, () => tab.run(`document.readyState === 'complete'`), 60);
      },
      raton: async (width, height) => {
        await tab.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
      },
      hay: (js, seconds) => until('x', () => tab.run(js), seconds).then(() => true, () => false),
    };
  };
  if (cierres) await navegador();

  // El perfil, con el motor de main.
  await motor('base', base);
  await a.run(`(async () => {
    await order('setName', { name: 'Lucía' });
    await order('createServer', { name: 'Montaña' });
    const chat = (await order('servers'))[0].id;
    window.where = { chat, channel: (await order('channels', { server: chat }))[0].id };
  })()`);
  // Entre los mensajes, al principio, en medio y al final, uno editado, uno borrado y uno con reacción.
  const especiales = (tramo) => a.run(`(async () => {
    const last = async () => (await order('messages', { ...where, limit: 5 })).reduce((x, m) => (m.ts > x.ts ? m : x));
    const di = async (text) => { await order('sendMessage', { ...where, text }); return (await last()).id; };
    const { chat } = where;
    await order('editMessage', { chat, id: await di('Con una errata'), text: 'Ya corregido' });
    await order('deleteMessage', { chat, id: await di('Para borrar') });
    await order('react', { chat, id: await di('Con reacción ${tramo}'), emoji: '🎉', on: true });
  })()`);
  await especiales(1);
  for (let from = 1; from <= MANY; from += 250) {
    await a.run(`(async () => {
      for (let i = ${from}; i < ${from + 250}; i++) await order('sendMessage', { ...where, text: 'Mensaje ' + i + ' de muchos' });
    })()`);
    if (from + 250 > MANY / 2 && from <= MANY / 2) await especiales(2);
  }
  await especiales(3);
  await a.run(`order('sendMessage', { ...where, text: 'El último de todos' })`);
  const antes = await leer();
  console.log('  guardado en main:', JSON.stringify(antes));
  ok(antes.total >= MANY && antes.editados === 3 && antes.sinCorregir === 0, 'el perfil está lleno');
  await sleep(1500);

  /** Doce procesos ocupados: un ordenador lento, para que dé tiempo a cortar a medias. */
  const cargar = () => {
    const carga = Array.from({ length: 12 }, () => spawn(process.execPath, ['-e', 'for(;;);'], { stdio: 'ignore' }));
    process.on('exit', () => carga.forEach((p) => p.kill('SIGKILL')));
    return () => carga.forEach((p) => p.kill('SIGKILL'));
  };
  const steps = cierres ? await cerrando() : relevo ? await relevado() : await seguido();

  /** Se cierra la pestaña, se mata el navegador y se cierra bien, siempre con la conversión a medias. */
  async function cerrando() {
    version('rama');
    const parar = cargar();
    const quedan = [];
    const abre = async () => {
      await a.send('Page.addScriptToEvaluateOnNewDocument', { source: WATCH });
      await a.raton(1440, 900);
      await a.go(`${url}/`);
    };
    /** Espera a que vaya a medias, pasada la primera tanda, y dice cuánto había y por dónde iba. */
    const aMedias = async (como) => {
      const va = await until('que vaya a medias', async () => {
        const t = (await a.run('window.__told')).filter((x) => x.total > 0).at(-1);
        return t?.done >= 5500 && t;
      }, 120);
      const visto = await seen();
      ok(va.done < va.total || va, `${como}: se corta a medias`);
      ok(!visto.some((s) => s.bad), `${como}: al abrir no sale ningún error`);
      quedan.push(va.total);
      console.log(`  ${como}, en ${va.done} de ${va.total}`);
    };

    await abre();
    await aMedias('cerrar la pestaña');
    const vieja = a;
    await pestana();
    await vieja.close();
    await abre();
    await aMedias('matar el navegador');
    const { dir, child } = chrome;
    child.kill('SIGKILL');
    await sleep(2000);
    await navegador(dir);
    await abre();
    await aMedias('cerrar el navegador');
    await chrome.send('Browser.close').catch(() => {});
    await until('que se cierre', () => chrome.child.exitCode !== null, 60);
    await navegador(dir);

    // El motor se queda parado de verdad a medias: a su minuto se puede
    // reintentar, y sigue donde iba. Se congela con el depurador.
    let motorDe = null;
    chrome.on((m) => {
      if (m.method === 'Target.attachedToTarget' && m.params.targetInfo.type === 'worker') motorDe = m.params.sessionId;
    });
    await a.send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
    await abre();
    await aMedias('reintentar');
    await chrome.send('Debugger.enable', {}, motorDe);
    await chrome.send('Debugger.pause', {}, motorDe);
    await sleep(1500);
    const cuantos = () => a.run('window.__told.length');
    const parado = await cuantos();
    const BOTON = `[...document.querySelectorAll('main [role=status] button')].find((b) => b.innerText === 'Reintentar')`;
    await sleep(45_000);
    ok((await cuantos()) === parado, 'reintentar: el motor está parado de verdad');
    ok(!(await a.run(`!!${BOTON}`)), 'reintentar: a los 45 s aún no lo ofrece');
    ok(await a.hay(`!!${BOTON}`, 30), 'reintentar: al minuto, sí');
    await a.shot('parado-de-verdad');
    // Y en la siguiente, otra recarga justo tras el último aviso, en el remate.
    await a.run(`(window.vieja = true, localStorage.setItem('prueba', 'remate'), ${BOTON}.click())`);
    ok(await a.hay(`!window.vieja && document.readyState === 'complete'`, 30), 'reintentar: vuelve a empezar');
    await until('que se recargue en el remate', () => a.run(`localStorage.getItem('prueba') === 'entera'`), 240);
    const remate = JSON.parse(await a.run(`localStorage.getItem('vueltas')`)).at(-1);
    ok(!remate.error, 'recargar en el remate: sin errores');
    quedan.push(Math.max(0, ...remate.told.map((t) => t.total ?? 0)));
    await until('que se abra la app', () => a.run(`!!document.querySelector('.shell')`), 240);
    parar();
    const steps = await seen();
    const told = await a.run('window.__told');
    quedan.push(Math.max(0, ...told.map((t) => t.total ?? 0)));
    console.log('  quedaban por convertir en cada apertura:', quedan.join(', '));
    ok(quedan.every((n, i) => i === 0 || n <= quedan[i - 1] - 5000) || quedan, 'cada vez sigue donde iba, sin empezar de cero');
    return steps;
  }

  /** El motor llega tarde: sale «Reintentar» y, al empezar la conversión, deja su sitio a la barra. */
  async function relevado() {
    const BOTON = `[...document.querySelectorAll('main button')].some((b) => b.innerText === 'Reintentar')`;
    const BARRA = `!!document.querySelector('[role=progressbar]')`;
    await a.send('Page.addScriptToEvaluateOnNewDocument', { source: WATCH });
    version('rama');
    await a.go(`${url}/vacia`);
    await a.run(`localStorage.setItem('prueba', 'despacio')`);
    await a.raton(1440, 900);
    const suelta = atasca(/\.wasm$/);
    await a.go(`${url}/`);
    ok(await a.hay(BOTON, 30), 'con el motor sin llegar, ofrece reintentar');
    await a.shot('relevo-1-aviso');
    suelta();
    ok(await a.hay(BARRA, 30), 'al llegar y convertir, sale la barra');
    ok(!(await a.run(BOTON)), 'y se quita «Reintentar»');
    await a.shot('relevo-2-barra');
    let vuelve = false;
    await until('que se abra la app', async () => {
      const [app, boton] = await a.run(`[!!document.querySelector('.shell'), ${BOTON}]`);
      vuelve ||= boton;
      return app;
    }, 240);
    ok(!vuelve, 'y no vuelve a salir mientras avanza');
    // Lo que se ve se apunta cada 30 ms: que la app abierta también esté apuntada.
    await until('que quede apuntado que se abrió', () => a.run(`window.__seen.some((s) => s.app)`), 10);
    return seen();
  }

  async function seguido() {
  await a.send('Page.addScriptToEvaluateOnNewDocument', { source: WATCH });
  version('rama');
  await a.go(`${url}/vacia`);
  await a.run(`localStorage.setItem('prueba', '${cortes ? 'pronto' : 'despacio'}')`);
  await sleep(1000);

  // Primera apertura: se recarga sola a medias y sigue.
  await a.raton(1440, 900);
  await a.go(`${url}/`);
  const nadie = async (js, seconds) => {
    // Nadie pulsa nada: si sale el error, se queda y la prueba falla.
    const end = Date.now() + seconds * 1000;
    while (Date.now() < end) {
      const [listo, error, modo] = await a.run(`[!!(${js}), /No se pudo iniciar/.test(document.body?.innerText ?? ''), localStorage.getItem('prueba')]`).catch(() => []);
      if (error) {
        await a.shot('recarga-error');
        throw new Error('sale el error al recargar, en: ' + modo + ' ' + (await a.run(`localStorage.getItem('vueltas')`)));
      }
      if (listo) return;
      await sleep(100);
    }
    throw new Error('no llegó: ' + js + ' ' + (await a.run(`localStorage.getItem('vueltas')`)));
  };
  // Un ordenador lento: GitHub convierte tan deprisa que el motor anterior
  // acabaría solo antes de que el navegador lo corte.
  const parar = cortes ? cargar() : () => {};
  if (cortes) {
    await nadie(`localStorage.getItem('prueba') === 'entera'`, 180);
    await nadie(`document.querySelector('.shell')`, 180);
  } else {
  await nadie(`document.querySelector('[role=progressbar]')`, 60);
  await sleep(200);
  const first = await seen();
  const start = first.find((s) => s.text === '' && !s.app)?.ms ?? 0;
  const told = first.find((s) => s.part !== null).ms;
  ok(told - start >= 950 || [start, told], 'no se explica antes de un segundo');
  const cabe = async (como) => {
    ok(
      await a.run(`(() => {
        if (!document.querySelector('[role=progressbar]')) return 'ya no está';
        return document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll('main h1, main p, main .bar')].every((e) => {
          const r = e.getBoundingClientRect();
          return r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight;
        });
      })()`),
      `cabe a ${como}`,
    );
    await a.shot(`progreso-${como}`);
  };
  for (const width of [1024, 1280, 1440, 1920]) {
    await a.raton(width, width === 1024 ? 768 : 900);
    await cabe(width);
  }
  // Y en una tableta, tumbada y de pie.
  for (const [w, h] of [[1180, 820], [820, 1180]]) {
    await a.size(w, h);
    ok(await a.run(`document.documentElement.dataset.tablet !== undefined`), `${w}x${h} se reconoce como tableta`);
    await cabe(`tableta-${w}x${h}`);
  }
  await a.raton(1440, 900);
  }
  await opened();
  parar();
  const steps = await seen();
  const after = await a.run('window.__told');
  const total = (v) => Math.max(0, ...v.told.map((t) => t.total ?? 0));
  if (cortes) {
    const vueltas = [...JSON.parse(await a.run(`localStorage.getItem('vueltas')`)), { modo: 'entera', error: steps.some((s) => s.bad), told: after }];
    for (const v of vueltas)
      console.log(`  ${v.modo}: primer aviso a los ${v.told[0]?.ms ?? '-'} ms, total ${total(v)}, llegó a ${Math.max(0, ...v.told.map((t) => t.done ?? 0))}, error ${v.error}`);
    const de = (modo) => vueltas.find((v) => v.modo === modo);
    ok(vueltas.map((v) => v.modo).join() === 'pronto,aviso,medio,seguida,final,entera' || vueltas.map((v) => v.modo), 'se recarga cinco veces, en cinco momentos');
    ok(!vueltas.some((v) => v.error), 'ninguna recarga enseña un error');
    ok((total(de('final')) > 0 && total(de('final')) <= total(de('medio')) - 5000) || [total(de('medio')), total(de('final'))], 'cortado a medias, sigue donde iba');
    ok(total(de('entera')) < total(de('final')) || [total(de('final')), total(de('entera'))], 'cortado cerca del final, queda menos por hacer');
  } else {
    ok(total({ told: after }) >= MANY || total({ told: after }), 'el motor cuenta todos los mensajes');
    ok((after.length > 1 && !after[0].ready) || after, 'los avisos llegan antes de abrir');
  }
    return steps;
  }
  const parts = steps.filter((s) => s.part !== null).map((s) => s.part);
  ok(!steps.some((s) => s.bad), 'tras recargar no sale ningún error');
  ok(parts.every((p, i) => i === 0 || p >= parts[i - 1]) || parts, 'el avance nunca retrocede');
  ok(new Set(steps.map((s) => s.text).filter((x) => x && !/^(Preparando friendzz|Está tardando)/.test(x))).size <= 1, 'el lector de pantalla lee el texto una vez');
  ok(new Set(steps.map((s) => s.spoken).filter(Boolean)).size <= 5, 'y el avance, de cuarto en cuarto');
  const last = steps.findIndex((s) => s.part >= 1);
  if (last >= 0) console.log('  del 100 % a la app:', steps.find((s) => s.app).ms - steps[last].ms, 'ms');
  await a.run(`localStorage.removeItem('prueba')`);
  await sleep(2500);
  await a.shot('abierta');

  // Con los datos enteros, y sin repetirse.
  await a.go(`${url}/`);
  await opened();
  ok(!(await seen()).some((s) => s.part !== null), 'la siguiente apertura no la enseña');
  await a.run(`[...document.querySelectorAll('.rail .row')].find((b) => /Montaña/.test(b.textContent + b.title)).click()`);
  ok(await a.hay(`document.body.innerText.includes('El último de todos')`, 30), 'se ve el último mensaje');

  // Lo guardado, mensaje a mensaje: recién abierto y cuando el motor acaba de rehacer lo antiguo.
  await motor('rama', rama);
  for (const [cuando, espera] of [['al abrir', 0], ['un rato después', 30_000]]) {
    await sleep(espera);
    const ahora = await leer();
    console.log(`  guardado en la nueva, ${cuando}:`, JSON.stringify(ahora));
    ok(ahora.total === antes.total || [antes.total, ahora.total], `${cuando}: el mismo número de mensajes`);
    ok(ahora.editados === 3 && ahora.sinCorregir === 0, `${cuando}: los editados conservan su texto final`);
    ok(ahora.huella === antes.huella, `${cuando}: todos los mensajes, iguales uno a uno`);
  }
  // Y si hubiera que volver a la anterior, los mismos mensajes.
  if (cierres) {
    await motor('base', base);
    const vuelta = await leer();
    console.log('  de vuelta en main:', JSON.stringify(vuelta));
    ok(vuelta.huella === antes.huella, 'de vuelta en main: todos los mensajes, iguales uno a uno');
    await a.run(`(async () => {
      const chat = (await order('servers')).find((s) => s.name === 'Montaña').id;
      const channel = (await order('channels', { server: chat }))[0].id;
      await order('sendMessage', { chat, channel, text: 'Escrito de vuelta' });
    })()`);
    ok((await leer()).total === antes.total + 1, 'de vuelta en main: se puede escribir');
  }
});
