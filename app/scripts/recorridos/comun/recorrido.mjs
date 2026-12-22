// Lo común a todos los recorridos: sirve la web compilada, crea dos personas
// inventadas y conectadas (Ana, con la interfaz, y Leo, solo su nodo) y maneja
// la pestaña de Ana con el dedo, el lápiz o el ratón.
//
//   node app/scripts/recorridos/<nombre>.mjs <dist nueva> <dist de main> <carpeta>
//
// En la carpeta quedan las capturas. Sale con error si algo no va bien.
import { existsSync, mkdirSync, readFileSync, readdirSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join, normalize, resolve } from 'node:path';
import { launch, openTab, sleep, until } from './chrome.mjs';
export { sleep, until };

const [rama, base, salida] = process.argv.slice(2).map((p) => resolve(p));
for (const dist of [rama, base])
  if (!salida || !existsSync(join(dist, 'index.html'))) {
    console.error('uso: node app/scripts/recorridos/<nombre>.mjs <dist nueva> <dist de main> <carpeta>');
    process.exit(2);
  }
mkdirSync(salida, { recursive: true });
export { salida };

let mal = 0;
/** Apunta una comprobación: solo `true` vale; lo demás se enseña. */
export function ok(value, name) {
  if (value !== true) mal++;
  console.log(value === true ? '  bien' : '  MAL ', name, value === true ? '' : JSON.stringify(value));
}

/** Algo raro que no es seguro que sea de la app: no hace fallar, pero se dice. */
export function aviso(value, name) {
  if (value !== true) console.log('  AVISO', name, JSON.stringify(value));
}

// ── Servidor ────────────────────────────────────────────────────────────

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.wasm': 'application/wasm',
  '.json': 'application/json',
  '.webmanifest': 'application/manifest+json',
  '.png': 'image/png',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
  '.webm': 'video/webm',
  '.mp4': 'video/mp4',
  '.woff2': 'font/woff2',
};

/** Sirve una de las dos versiones, con las cabeceras de la web publicada. */
async function serve() {
  const config = new URL('../../../vercel.json', import.meta.url);
  const headers = JSON.parse(readFileSync(config)).headers.find((h) => h.source === '/(.*)').headers;
  // `hold`: lo que coincida se queda sin contestar hasta soltarlo. `asked`: lo pedido.
  const box = { dist: rama, broken: null, hold: null, held: [], cut: [], asked: [] };
  const server = createServer((req, res) => {
    const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
    for (const h of headers) res.setHeader(h.key, h.value);
    res.setHeader('Cache-Control', 'no-store');
    if (path === '/vacia') {
      res.setHeader('Content-Type', TYPES['.html']);
      return res.end('<!doctype html><title>prueba</title>');
    }
    box.asked.push(path);
    const file = join(box.dist, normalize(path === '/' ? '/index.html' : path));
    if (!file.startsWith(box.dist) || !existsSync(file)) return res.writeHead(404).end();
    res.setHeader('Content-Type', TYPES[extname(file)] ?? 'application/octet-stream');
    if (box.broken?.test(path)) return res.writeHead(503).end();
    const send = () => res.end(readFileSync(file));
    if (!box.hold?.test(path)) return send();
    // Llegan las cabeceras y nada más, como una descarga atascada.
    res.flushHeaders();
    box.held.push(send);
    box.cut.push(() => res.destroy());
  });
  await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
  box.port = server.address().port;
  return box;
}

// ── Personas ────────────────────────────────────────────────────────────

/** El nodo de una persona sin interfaz: se le habla con `call`. */
async function person(chrome, web, host) {
  const worker = readdirSync(join(web.dist, 'assets')).find((f) => /^worker-.*\.js$/.test(f));
  const page = await openTab(chrome, `http://${host}.localhost:${web.port}/vacia`, salida);
  await page.run(`new Promise((ok, no) => {
    const w = new Worker('/assets/${worker}', { type: 'module', name: 'public' });
    const waiting = new Map();
    let next = 1;
    window.order = (cmd, args) => new Promise((ok, no) => {
      waiting.set(next, [ok, no]);
      w.postMessage({ kind: 'call', id: next++, cmd, args });
    });
    w.onmessage = ({ data }) => {
      if (data.kind === 'ready') ok();
      if (data.kind === 'failed') no(new Error(data.error));
      if (data.kind !== 'result') return;
      const [good, bad] = waiting.get(data.id);
      waiting.delete(data.id);
      data.ok ? good(data.value) : bad(new Error(data.error));
    };
  })`);
  const call = async (cmd, args = {}) =>
    JSON.parse(await page.run(`order(${JSON.stringify(cmd)},${JSON.stringify(args)})`));
  return { ...page, call };
}

const DRAWING = [
  { t: 'rect', x: -260, y: -120, w: 180, h: 110 },
  { t: 'ellipse', x: 60, y: -140, w: 170, h: 120, color: '#9fd0ab' },
  { t: 'arrow', x: -70, y: -65, w: 120, h: -10 },
  { t: 'text', x: -230, y: -85, w: 120, h: 30, text: 'Salida 9:00', size: 20 },
  { t: 'text', x: 100, y: -95, w: 90, h: 30, text: 'Mirador', size: 20 },
];

/** Ana y Leo comparten el servidor «Prueba», con mensajes y un tablero. */
async function people(chrome, web) {
  const [ana, leo] = await Promise.all(['ana', 'leo'].map((h) => person(chrome, web, h)));
  await ana.call('setName', { name: 'Ana' });
  await leo.call('setName', { name: 'Leo' });
  await ana.call('createServer', { name: 'Prueba' });
  const chat = (await ana.call('servers'))[0].id;
  await ana.call('createChannel', { server: chat, name: 'otro', kind: 'text' });
  await ana.call('createChannel', { server: chat, name: 'voz', kind: 'voice' });
  await leo.call('joinServer', { code: await ana.call('createInvite', { server: chat }) });
  await until('que Leo entre', async () => (await ana.call('members', { server: chat })).length === 2, 90);
  const channels = await ana.call('channels', { server: chat });
  const same = async () => (await leo.call('channels', { server: chat })).length === channels.length;
  await until('que Leo vea los canales', same, 90);
  await leo.call('addContact', { code: await ana.call('friendCode') });
  await until('que Leo tenga el contacto', async () => (await leo.call('contacts')).length > 0, 60);
  await ana.call('addContact', { code: await leo.call('friendCode') });
  for (const name of ['Senderismo', 'Familia']) await ana.call('createServer', { name });
  const at = { chat, channel: channels[0].id };
  for (const [who, text] of [
    [ana, 'Mensaje con conversación'],
    [leo, '¿Al final vamos el sábado? He mirado el tiempo y da sol toda la mañana.'],
    [leo, 'Podemos salir a las nueve.'],
    [ana, 'Perfecto. Dibujo la ruta en el tablero y la vemos entre todos.'],
    [leo, 'Genial, yo llevo el café.'],
  ]) {
    await who.call('sendMessage', { ...at, text });
    await sleep(250);
  }
  await ana.call('addBoard', at);
  const items = DRAWING.map((d, i) => ({
    id: String(i + 1).padStart(32, '0'),
    data: JSON.stringify({ color: '#ededed', size: 3, z: i + 1, ...d }),
  }));
  await ana.call('boardPut', { ...at, items });
  for (const who of [ana, leo])
    await until(
      'que lleguen los mensajes',
      async () => (await who.call('messages', { ...at, limit: 9 })).length >= 5,
      90,
    );
  await until(
    'que Leo vea el tablero',
    async () => (await leo.call('board', at)).length === DRAWING.length,
    90,
  );
  await sleep(1500);
  await ana.close();
  return { leo, at };
}

// ── La pestaña de Ana ───────────────────────────────────────────────────

async function hands(a, web, origin) {
  /** Pantalla táctil sin ratón, como una tableta. */
  const size = async (w, h, sw = w, sh = h) => {
    await a.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
    const metrics = {
      width: w,
      height: h,
      screenWidth: sw,
      screenHeight: sh,
      deviceScaleFactor: 1,
      mobile: true,
    };
    await a.send('Emulation.setDeviceMetricsOverride', metrics);
    await sleep(350);
  };
  /** Escritorio con ratón. */
  const raton = async (width, height) => {
    await a.send('Emulation.setTouchEmulationEnabled', { enabled: false });
    await a.send('Emulation.setDeviceMetricsOverride', {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await sleep(350);
  };
  // Espera a que cargue: con dos órdenes seguidas, Chrome a veces ni pide la
  // segunda página y se queda en blanco. Navegando desde la página no pasa.
  const go = async (url) => {
    await a.send('Page.navigate', { url });
    await until(`que cargue ${url}`, () => a.run(`document.readyState==='complete'`), 40);
  };
  const load = async () => {
    await go(`${origin}/`);
    await sleep(1200);
    await until(
      'que se abra la app',
      () =>
        a.run(`(() => {
          if (document.querySelector('.shell')) return true;
          [...document.querySelectorAll('nav button')].find((b) => /Abrir friendzz/.test(b.innerText))?.click();
          return false;
        })()`),
      40,
    );
    await until(
      'que salgan los servidores',
      () => a.run(`document.querySelectorAll('.rail .row').length>=3`),
      20,
    );
    await sleep(700);
  };
  const T = (type, points) =>
    a.send('Input.dispatchTouchEvent', { type, touchPoints: points.map(([x, y, id = 0]) => ({ x, y, id })) });
  /** El centro de un elemento: selector de CSS o una expresión entre paréntesis. */
  const at = (sel) => {
    const find = sel.startsWith('(') ? sel : `document.querySelector(${JSON.stringify(sel)})`;
    return a.run(`(() => {
      const r = ${find}?.getBoundingClientRect();
      return r ? [r.x + r.width / 2, r.y + r.height / 2] : null;
    })()`);
  };
  const where = async (sel) => {
    const p = Array.isArray(sel) ? sel : await at(sel);
    if (!p) throw new Error('no está ' + sel);
    return p;
  };
  const tap = async (sel) => {
    await T('touchStart', [await where(sel)]);
    await sleep(40);
    await T('touchEnd', []);
    await sleep(350);
  };
  const hold = async (sel, ms = 700) => {
    await T('touchStart', [await where(sel)]);
    await sleep(ms);
    await T('touchEnd', []);
    await sleep(300);
  };
  /** Levanta el dedo ya parado: Chrome 158 se come el toque que sigue a un
   * dedo levantado en plena carrera, salvo donde la app lo evita (tablero.mjs). */
  const suelta = async () => {
    await sleep(100);
    await T('touchEnd', []);
  };
  const swipe = async (x1, y1, x2, y2, n = 8) => {
    await T('touchStart', [[x1, y1]]);
    for (let i = 1; i <= n; i++) {
      await T('touchMove', [[x1 + ((x2 - x1) * i) / n, y1 + ((y2 - y1) * i) / n]]);
      await sleep(16);
    }
    await suelta();
    await sleep(400);
  };
  const pen = async (points) => {
    const event = { button: 'left', clickCount: 1, pointerType: 'pen', force: 0.5 };
    const send = (type, [x, y], buttons) =>
      a.send('Input.dispatchMouseEvent', { ...event, type, x, y, buttons });
    await send('mousePressed', points[0], 1);
    for (const p of points.slice(1)) {
      await send('mouseMoved', p, 1);
      await sleep(16);
    }
    await send('mouseReleased', points.at(-1), 0);
    await sleep(300);
  };
  const boton = (re) =>
    `([...document.querySelectorAll('button')].find(b=>${re}.test((b.title||'')+(b.ariaLabel||'')+b.innerText)&&b.offsetWidth))`;
  const hay = (js, seconds = 15) =>
    until('x', () => a.run(js), seconds).then(
      () => true,
      () => false,
    );
  return { size, raton, go, load, T, at, tap, hold, swipe, suelta, pen, boton, hay };
}

// ── El recorrido ────────────────────────────────────────────────────────

/** Prepara todo, hace el recorrido y sale: con error si algo no fue bien. */
/** `anima`: con dibujo por programa, para que salga la animación de entrada sin tarjeta gráfica. */
export async function recorrido(steps, { anima = false } = {}) {
  let a;
  try {
    const web = await serve();
    const dibuja = ['--enable-unsafe-swiftshader', '--use-angle=swiftshader', '--ignore-gpu-blocklist'];
    const chrome = await launch(undefined, anima ? dibuja : []);
    const { leo, at } = await people(chrome, web);
    const origin = `http://ana.localhost:${web.port}`;
    a = await openTab(chrome, `${origin}/vacia`, salida);
    await a.send('Emulation.setFocusEmulationEnabled', { enabled: true });
    // En español también a quien entre por otra dirección, sea cual sea el idioma de la máquina.
    const source = `try { localStorage.setItem('friendzz.idioma', 'es') } catch {}`;
    await a.send('Page.addScriptToEvaluateOnNewDocument', { source });
    Object.assign(a, await hands(a, web, origin), { port: web.port, origin });
    await a.raton(1440, 900);
    await a.load();
    await steps({
      a,
      leo,
      T: at,
      /** Cambia la versión que se sirve; vale desde la siguiente carga. */
      version: (name) => (web.dist = name === 'base' ? base : rama),
      /** Atasca las descargas que coincidan. Devuelve cómo soltarlas. */
      atasca: (hold) => {
        web.hold = hold;
        return () => {
          web.hold = null;
          web.cut.length = 0;
          for (const send of web.held.splice(0)) send();
        };
      },
      /** El servidor contesta con un error a lo que coincida; sin nada, vuelve a ir bien. */
      averia: (re = null) => (web.broken = re),
      /** Corta a medias las que estén atascadas. */
      corta: () => {
        web.hold = null;
        web.held.length = 0;
        for (const cut of web.cut.splice(0)) cut();
      },
      /** Lo que se ha pedido al servidor desde la última vez que se preguntó. */
      pedido: () => web.asked.splice(0),
      permiso: (name) =>
        a.send('Browser.setPermission', { permission: { name }, setting: 'granted', origin }),
    });
    ok(a.errors.length === 0 || a.errors.slice(0, 5), 'sin fallos sin atrapar en la página');
  } catch (e) {
    ok(e.stack, 'el recorrido llega hasta el final');
    await a?.shot('fallo').catch(() => {});
  }
  if (a?.logs.length) console.log('  errores que escribió la app:', a.logs.slice(0, 10));
  console.log(mal ? `${mal} fallos` : 'todo bien');
  process.exit(mal ? 1 : 0);
}
