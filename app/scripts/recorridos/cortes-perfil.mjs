// Comprueba que un perfil creado con una versión anterior de la web se abre con
// la nueva sin perder nada. Hay que pasarla antes de publicar: los datos solo
// están en el navegador de cada persona y no hay copia.
//
//     node scripts/recorridos/cortes-perfil.mjs <dist nueva> <dist anterior> [carpeta]
//
// Crea tres personas inventadas con la versión anterior (a una la expulsan del
// servidor) y llena sus perfiles, con un canal de miles de mensajes. Apunta todo
// lo que se puede leer y lo compara tras abrirlos, en la misma dirección, con
// la nueva. Con una carpeta, deja ahí una captura y los datos.
//
// Usa el Chrome instalado (o el de la variable CHROME) con un perfil vacío que
// se borra al acabar. Las personas se conectan por el relay público, igual que
// en la web publicada: hace falta internet. Tarda unos minutos. Cómo conseguir
// el `dist` de la versión publicada está en CONTRIBUTING.md.
//
// La parte «vueltas» repite solo el paso de quien vuelve a un servidor mientras
// a otro se le corta la página: falla de vez en cuando, y una vez no basta para
// verlo. Antes de publicar se pasa la larga, `cortes-perfil-largo`.
// partes: perfil vueltas
// repite: 3
// primero: es de los que más tardan
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Cuántas veces se repite ese paso; con cero, el recorrido entero. */
const VUELTAS = Number(process.env.VUELTAS ?? (process.env.PARTE === 'vueltas' ? 4 : 0));

const app = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const [newDist, oldDist, out] = process.argv.slice(2).map((p) => resolve(p));
for (const dist of [oldDist, newDist]) {
  if (!dist || !existsSync(join(dist, 'index.html'))) {
    console.error('uso: node scripts/recorridos/cortes-perfil.mjs <dist nueva> <dist anterior> [carpeta]');
    process.exit(2);
  }
}
const work = mkdtempSync(join(tmpdir(), 'friendzz-cortes-'));
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

async function until(what, test, seconds = 90) {
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    const value = await test();
    if (value) return value;
    await sleep(500);
  }
  throw new Error(`no llegó a pasar: ${what}`);
}

// ── Servidor ────────────────────────────────────────────────────────────

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.wasm': 'application/wasm',
  '.json': 'application/json',
  '.png': 'image/png',
  '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2',
};
const headers = JSON.parse(readFileSync(join(app, 'vercel.json'), 'utf8'))
  .headers.find((h) => h.source === '/(.*)')
  .headers.map((h) => [h.key, h.value]);

/** Qué versión recibe cada persona: cada una entra por su dirección. */
const serving = Object.fromEntries(['localhost', '127.0.0.1', 'carla.localhost', 'dani.localhost', 'eva.localhost', 'gus.localhost', 'hugo.localhost', 'ivan.localhost'].map((h) => [h, oldDist]));

const server = createServer((req, res) => {
  const dist = serving[req.headers.host?.split(':')[0]];
  const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  for (const [k, v] of headers) res.setHeader(k, v);
  res.setHeader('Cache-Control', 'no-store');
  // Una página sin nada, para hablar con el nodo sin la interfaz.
  if (path === '/vacia') {
    res.setHeader('Content-Type', TYPES['.html']);
    return res.end('<!doctype html><title>prueba</title>');
  }
  const file = join(dist ?? '', normalize(path === '/' ? '/index.html' : path));
  if (!dist || !file.startsWith(dist) || !existsSync(file)) return res.writeHead(404).end();
  res.setHeader('Content-Type', TYPES[extname(file)] ?? 'application/octet-stream');
  res.end(readFileSync(file));
});

// ── Chrome ──────────────────────────────────────────────────────────────

async function launch() {
  const path = [process.env.CHROME, '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/microsoft-edge']
    .filter(Boolean)
    .find(existsSync);
  if (!path) throw new Error('no encuentro Chrome: di dónde está con la variable CHROME');
  const dir = join(work, 'chrome');
  const child = spawn(
    path,
    ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${dir}`, '--no-first-run', '--window-size=1440,900', 'about:blank'],
    { stdio: 'ignore' },
  );
  const portFile = join(dir, 'DevToolsActivePort');
  const [port, route] = await until('que arranque Chrome', () => {
    const lines = existsSync(portFile) ? readFileSync(portFile, 'utf8').split('\n') : [];
    return lines.length > 1 && lines;
  });
  const ws = new WebSocket(`ws://127.0.0.1:${port}${route}`);
  await new Promise((ok, no) => ((ws.onopen = ok), (ws.onerror = no)));
  let next = 1;
  const waiting = new Map();
  const errors = [];
  ws.onmessage = ({ data }) => {
    const msg = JSON.parse(data);
    if (msg.id) {
      const [ok, no] = waiting.get(msg.id);
      waiting.delete(msg.id);
      return msg.error ? no(new Error(msg.error.message)) : ok(msg.result);
    }
    if (msg.method === 'Runtime.exceptionThrown') {
      const d = msg.params.exceptionDetails;
      errors.push(d.exception?.description ?? d.text);
    }
  };
  const send = (method, params = {}, sessionId) =>
    new Promise((ok, no) => {
      waiting.set(next, [ok, no]);
      ws.send(JSON.stringify({ id: next++, method, params, sessionId }));
    });
  const close = async () => {
    const gone = new Promise((ok) => child.once('exit', ok));
    await send('Browser.close').catch(() => child.kill());
    await gone;
  };
  return { send, errors, close };
}

/** Abre una página y devuelve cómo ejecutar cosas en ella. */
async function open(chrome, url) {
  const { targetId } = await chrome.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await chrome.send('Target.attachToTarget', { targetId, flatten: true });
  const send = (method, params) => chrome.send(method, params, sessionId);
  await send('Runtime.enable');
  await send('Page.enable');
  await send('Page.navigate', { url });
  const run = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) {
      throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    }
    return r.result.value;
  };
  await until(`que cargue ${url}`, () =>
    run('location.href !== "about:blank" && document.readyState === "complete"').catch(() => false),
  );
  return { send, run, close: () => chrome.send('Target.closeTarget', { targetId }) };
}

/** El nodo de una persona, sin interfaz: el mismo worker que usa la web. */
async function person(chrome, host) {
  const worker = readdirSync(join(serving[host], 'assets')).find((f) => /^worker-.*\.js$/.test(f));
  if (!worker) throw new Error('no encuentro el worker en la versión compilada');
  const page = await open(chrome, `http://${host}:${server.address().port}/vacia`);
  await page.run(`new Promise((ok, no) => {
    const w = new Worker('/assets/${worker}', { type: 'module', name: 'public' });
    const waiting = new Map();
    let next = 1;
    window.order = (cmd, args) => new Promise((ok, no) => {
      waiting.set(next, [ok, no]);
      w.postMessage({ kind: 'call', id: next++, cmd, args });
    });
    w.onerror = (e) => no(new Error(e.message || 'el worker no arrancó'));
    w.onmessage = ({ data }) => {
      if (data.kind === 'ready') ok();
      if (data.kind === 'failed') no(new Error(data.error));
      if (data.kind === 'result') {
        const [ok, no] = waiting.get(data.id);
        waiting.delete(data.id);
        data.ok ? ok(data.value) : no(new Error(data.error));
      }
    };
  })`);
  const call = async (cmd, args = {}) => {
    try {
      return JSON.parse(await page.run(`order(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`));
    } catch (e) {
      throw new Error(`${host} ${cmd}: ${e.message}`);
    }
  };
  return { call, run: page.run, close: page.close };
}

// ── Lo que se guarda y lo que se mira ───────────────────────────────────

const PNG =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
// Más de un trozo de los que guarda la base, y que no se parezca a nada.
const BIG = Buffer.from(Uint8Array.from({ length: 700_000 }, (_, i) => (i * 31 + (i >> 8) * 7) & 255)).toString('base64');

async function upload({ call }, data) {
  const upload = await call('uploadBegin');
  // Múltiplos de 4: cada trozo es base64 por sí solo.
  for (let i = 0; i < data.length; i += 400_000) {
    await call('uploadAppend', { upload, data: data.slice(i, i + 400_000) });
  }
  return upload;
}

/** Cuántos mensajes lleva el canal largo. */
const MANY = 3000;

const all = (p, chat, channel) => p.call('messages', { chat, channel, limit: 100 });
const find = (list, text) => list.find((m) => m.text === text);

/** Los mensajes de una conversación, desde el último hasta el primero. */
async function history(p, at) {
  const out = [];
  for (let before; ; before = out.at(-1).ts) {
    const page = (await p.call('messages', { ...at, before, limit: 200 })).reverse();
    const fresh = page.filter((m) => !out.some((o) => o.id === m.id));
    if (!fresh.length) return out;
    out.push(...fresh);
  }
}

/** Llena los perfiles con un poco de todo. */
async function fill(ana, beto, carla) {
  await ana.call('setName', { name: 'Ana Prueba' });
  await beto.call('setName', { name: 'Beto Prueba' });
  await ana.call('setHandle', { text: 'ana_prueba' });
  await ana.call('setStatus', { status: 'away', text: 'Probando' });
  await ana.call('setAvatar', { data: PNG });

  // Contactos y mensajes privados.
  await ana.call('addContact', { code: await beto.call('friendCode') });
  const toBeto = await until('que Ana y Beto se conecten', async () => {
    const c = (await ana.call('contacts')).find((c) => c.name === 'Beto Prueba');
    return c?.online && c;
  });
  // A quien recibe le aparece el contacto con el primer mensaje.
  await ana.call('sendMessage', { chat: toBeto.chat, text: 'Hola, Beto 👋' });
  const toAna = await until('que Beto tenga a Ana', async () =>
    (await beto.call('contacts')).find((c) => c.name === 'Ana Prueba'),
  );
  await until('que llegue el privado', async () => find(await all(beto, toAna.chat), 'Hola, Beto 👋'));
  await beto.call('sendMessage', { chat: toAna.chat, text: 'Hola, Ana' });
  await until('que llegue la respuesta', async () => find(await all(ana, toBeto.chat), 'Hola, Ana'));

  // Servidor con sus canales.
  await ana.call('createServer', { name: 'Servidor de prueba' });
  const chat = (await ana.call('servers'))[0].id;
  await ana.call('setServerDescription', { server: chat, text: 'Para comprobar' });
  await ana.call('setServerIcon', { server: chat, data: PNG });
  await ana.call('createChannel', { server: chat, name: 'ideas', kind: 'text' });
  await ana.call('createChannel', { server: chat, name: 'hablar', kind: 'voice' });
  await beto.call('joinServer', { code: await ana.call('createInvite', { server: chat }) });
  await until('que Beto entre', async () => (await ana.call('members', { server: chat })).length === 2);
  const channel = (await ana.call('channels', { server: chat })).find((c) => c.name === 'ideas').id;
  const at = { chat, channel };
  await until('que Beto vea los canales', async () =>
    (await beto.call('channels', { server: chat })).some((c) => c.id === channel),
  );

  // Carla entra, escribe, y la expulsan.
  await carla.call('setName', { name: 'Carla Prueba' });
  await carla.call('joinServer', { code: await ana.call('createInvite', { server: chat }) });
  await until('que Carla vea los canales', async () =>
    (await carla.call('channels', { server: chat })).some((c) => c.id === channel),
  );
  await carla.call('sendMessage', { ...at, text: 'De Carla' });
  await until('que llegue lo de Carla', async () => find(await all(ana, chat, channel), 'De Carla'));
  const gone = (await ana.call('members', { server: chat })).find((m) => m.name === 'Carla Prueba').id;
  await ana.call('expelMember', { server: chat, id: gone });
  await until('que Carla salga', async () => !(await carla.call('servers')).length);

  // Un canal con mucho escrito.
  await ana.call('createChannel', { server: chat, name: 'largo', kind: 'text' });
  const long = { chat, channel: (await ana.call('channels', { server: chat })).find((c) => c.name === 'largo').id };
  for (let from = 1; from <= MANY; from += 250) {
    await ana.run(`(async () => {
      for (let i = ${from}; i < ${from + 250} && i <= ${MANY}; i++) {
        await order('sendMessage', { ...${JSON.stringify(long)}, text: 'Mensaje ' + i + ' de muchos' });
      }
    })()`);
  }
  await until('que a Beto le llegue el canal largo', async () => find(await all(beto, long.chat, long.channel), `Mensaje ${MANY} de muchos`), 300);

  // Mensajes de todas las clases.
  await ana.call('sendMessage', { ...at, text: 'Primer mensaje' });
  const first = find(await all(ana, chat, channel), 'Primer mensaje');
  await until('que Beto lo reciba', async () => find(await all(beto, chat, channel), 'Primer mensaje'));
  await beto.call('sendMessage', { ...at, text: 'Una respuesta', replyTo: first.id });
  await beto.call('sendMessage', { ...at, text: 'En la conversación', thread: first.id });
  await beto.call('react', { chat, id: first.id, emoji: '🎉' });
  await ana.call('sendMessage', { ...at, text: 'Con una erata' });
  await ana.call('editMessage', { chat, id: find(await all(ana, chat, channel), 'Con una erata').id, text: 'Ya corregido' });
  await ana.call('sendMessage', { ...at, text: 'Para borrar' });
  await ana.call('deleteMessage', { chat, id: find(await all(ana, chat, channel), 'Para borrar').id });
  await ana.call('sendPoll', { ...at, text: '¿Cuándo?', options: ['Hoy', 'Mañana'] });
  await ana.call('votePoll', { chat, id: find(await all(ana, chat, channel), '¿Cuándo?').id, choices: [1] });
  await ana.call('sendFile', {
    ...at, text: 'Una foto', upload: await upload(ana, PNG), name: 'foto.png', mime: 'image/png', width: 1, height: 1,
  });
  await ana.call('sendFile', {
    ...at, text: 'Un archivo', upload: await upload(ana, BIG), name: 'datos.bin', mime: 'application/octet-stream',
  });

  // Artefactos.
  const me = (await ana.call('me')).id;
  await ana.call('addWiki', at);
  const article = await ana.call('wikiAdd', { ...at, title: 'Cómo empezar', text: '# Título\n\nTexto con **negrita**.' });
  await ana.call('wikiEdit', { chat, id: article, title: 'Cómo empezar', text: '# Título\n\nTexto cambiado.' });
  await ana.call('addTasks', at);
  await ana.call('taskAdd', { ...at, title: 'Pendiente', note: 'Con nota', member: me });
  const done = await ana.call('taskAdd', { ...at, title: 'Terminada', member: me });
  await ana.call('taskDone', { chat, id: done, on: true });
  await ana.call('addCalendar', at);
  const start = Date.UTC(2027, 0, 15, 15);
  await ana.call('calendarPut', { ...at, title: 'Reunión', note: 'En línea', start, end: start + 3_600_000, color: 2 });
  await ana.call('addBoard', at);
  await ana.call('boardPut', {
    ...at,
    items: [{ id: '00112233445566778899aabbccddeeff', data: '{"t":"text","x":10,"y":10,"text":"En el tablero"}' }],
  });

  // Notas, solo para mí.
  const notes = await ana.call('notes');
  await ana.call('sendMessage', { chat: notes, text: 'Nota privada' });

  await until('que a Beto le llegue todo', async () => {
    const list = await all(beto, chat, channel);
    return (
      ['Ya corregido', '¿Cuándo?', 'Una foto', 'Un archivo'].every((t) => find(list, t)) &&
      (await beto.call('wiki', at)).length && (await beto.call('tasks', at)).length === 2
    );
  });
  await until('que a Ana le llegue todo', async () => {
    const list = await all(ana, chat, channel);
    return find(list, 'Una respuesta') && find(list, 'Primer mensaje').reactions.length;
  });
  return { chat, channel };
}

/** Todo lo que la interfaz puede leer de un perfil. */
async function read(p) {
  const all = {};
  for (const cmd of ['me', 'contacts', 'servers', 'inbox', 'stickerPacks', 'gifs', 'drafts', 'hiddenServers']) all[cmd] = await p.call(cmd);
  all.security = await p.call('security');
  const places = all.contacts.map((c) => [c.name, c.chat, undefined]);
  places.push(['notas', await p.call('notes'), undefined]);
  for (const s of all.servers) {
    const server = s.id;
    // Salen primero los conectados: aquí, siempre en el mismo orden.
    all[`${s.name}: miembros`] = (await p.call('members', { server })).sort((a, b) => (a.id < b.id ? -1 : 1));
    all[`${s.name}: vetos`] = await p.call('bans', { server }).catch((e) => 'sin permiso');
    const channels = (all[`${s.name}: canales`] = await p.call('channels', { server }));
    for (const c of channels) if (c.kind === 'text') places.push([`${s.name} #${c.name}`, server, c.id]);
  }
  for (const [name, chat, channel] of places) {
    const at = { chat, channel };
    const messages = (all[`${name}: mensajes`] = await p.call('messages', { ...at, limit: 100 }));
    for (const cmd of ['artifacts', 'wiki', 'tasks', 'calendar', 'board', 'mediaCounts']) {
      all[`${name}: ${cmd}`] = await p.call(cmd, at);
    }
    if (name.endsWith('#largo')) all[`${name}: entero`] = (await history(p, at)).map((m) => [m.id, m.text]);
    for (const a of all[`${name}: wiki`]) all[`artículo ${a.title}`] = await p.call('wikiArticle', { chat, id: a.id });
    for (const m of messages) {
      if (m.thread) all[`conversación de «${m.text}»`] = await p.call('thread', { chat, id: m.id });
      if (m.file?.ready) all[`contenido de ${m.file.name}`] = await p.call('readFile', { id: m.file.id });
    }
  }
  return all;
}

/** Lo que cambia solo con el paso del tiempo o según quién esté conectado. */
const LIVE = new Set(['online', 'status', 'statusText', 'lastTs']);

/** Dónde falta o cambia algo de `before`. Lo añadido en `after` está bien. */
function lost(before, after, path = '') {
  if (before === null || typeof before !== 'object') return before === after ? [] : [path];
  if (after === null || typeof after !== 'object') return [path];
  if (Array.isArray(before) && before.length !== after.length) return [`${path} (${before.length} → ${after.length})`];
  return Object.keys(before).flatMap((k) =>
    LIVE.has(k) && path !== 'me' ? [] : lost(before[k], after[k], path ? `${path} › ${k}` : k),
  );
}

let failed = 0;
function check(what, problems) {
  if (problems.length) failed++;
  console.log(`${problems.length ? '✗' : '✓'} ${what}`);
  for (const p of problems.slice(0, 20)) console.log(`    ${p}`);
}

// ── Lo que añade esta prueba (Núcleo y navegador, 21-12-2026) ────────────
// Además de lo de `perfiles.mjs`: quien sale, quien vuelve tras una
// expulsión, vetos, borradores de antes, cortar la actualización a medias,
// cuánto tarda y qué se ve, y las dos versiones a la vez en un servidor.

const A = 'localhost';
const B = '127.0.0.1';
const C = 'carla.localhost';
const D = 'dani.localhost';
const E = 'eva.localhost';
const G = 'gus.localhost';
const H = 'hugo.localhost';
const I = 'ivan.localhost';
const NAMES = { [A]: 'Ana', [B]: 'Beto', [C]: 'Carla', [D]: 'Dani', [E]: 'Eva', [G]: 'Gus', [H]: 'Hugo' };
const shots = out ?? join(work, 'capturas');
mkdirSync(shots, { recursive: true });

const ids = async (p, server) => (await p.call('members', { server })).map((m) => m.id).sort();
const inServer = async (p, server) => (await p.call('servers')).some((s) => s.id === server);

/** Usa una invitación. Que entre de verdad lo comprueba quien llama. */
async function accept(p, inviter, server, name) {
  try {
    await p.call('joinServer', { code: await inviter.call('createInvite', { server }) });
  } catch (e) {
    // Si no llega a quien invitó, la app lo completa sola cuando lo encuentra.
    if (!/se completará/.test(e.message)) throw e;
    console.log(`  (${name}: la entrada queda pendiente y se completa sola)`);
  }
}

async function join_(p, inviter, server, name) {
  await p.call('setName', { name });
  await accept(p, inviter, server, name);
  await until(`que ${name} entre`, () => inServer(p, server), 180);
  // Que se vea a sí misma dentro: hasta entonces no puede escribir.
  const me = (await p.call('me')).id;
  try {
    // Cuánto tarda, y si avanza mientras tanto: lo guardado va en aumento.
    const t0 = Date.now();
    let said = 0;
    const got = async () => {
      let n = 0;
      for (const c of await p.call('channels', { server })) if (c.kind === 'text') n += (await history(p, { chat: server, channel: c.id })).length;
      return n;
    };
    await until(`que ${name} se vea dentro`, async () => {
      const dentro = (await ids(p, server)).includes(me);
      const s = Math.round((Date.now() - t0) / 1000);
      if (dentro && s >= 5) console.log(`  ${name} se ve dentro a los ${s} s`);
      if (!dentro && s >= said + 15) {
        said = s;
        const kb = await p.run('navigator.storage.estimate().then((e) => Math.round(e.usage / 1024))').catch(() => '?');
        console.log(`  ${name}, ${s} s: ${await got()} mensajes, ${kb} KB guardados, aún sin verse dentro`);
      }
      return dentro;
    }, 300);
  } catch (e) {
    const names = async (q) => (await q.call('members', { server })).map((m) => `${m.name}${m.id === me ? '*' : ''}`);
    console.log(`  ${name} ve: ${await names(p)}; quien invitó ve: ${await names(inviter)}`);
    console.log(`  servidores de ${name}: ${JSON.stringify((await p.call('servers')).map((x) => x.name))}`);
    throw e;
  }
}

/** Abre la interfaz de verdad y apunta qué se ve, hasta que enseña el servidor. */
async function openUi(chrome, host, label, cutAt) {
  chrome.errors.length = 0;
  const t0 = Date.now();
  const page = await open(chrome, `http://${host}:${server.address().port}/`);
  if (cutAt != null) {
    await sleep(cutAt);
    await page.close();
    return { cut: cutAt };
  }
  const timeline = [];
  let ready = null;
  for (const at of [300, 1000, 2000, 3500, 5000, 8000, 12000, 20000, 30000, 45000, 60000]) {
    await sleep(Math.max(0, at - (Date.now() - t0)));
    const text = await page.run('document.body.innerText.slice(0, 300)').catch(() => '');
    const seen = await page
      .run('document.body.innerText.includes("Servidor de prueba") || [...document.querySelectorAll("button,a,[aria-label]")].some((b) => (b.ariaLabel ?? b.title ?? "").includes("Servidor de prueba"))')
      .catch(() => false);
    const { data } = await page.send('Page.captureScreenshot', {});
    const file = join(shots, `${label}-${String(at).padStart(5, '0')}ms.png`);
    writeFileSync(file, Buffer.from(data, 'base64'));
    timeline.push({ at, seen, text: text.replace(/\s+/g, ' ').slice(0, 160) });
    if (seen && !ready) ready = Date.now() - t0;
    if (seen && at >= 2000) break;
  }
  await page.close();
  return { ready, timeline, errors: [...chrome.errors] };
}

function report(label, r) {
  console.log(`    ${label}: ${r.ready ? `lista en ${(r.ready / 1000).toFixed(1)} s` : 'NO llegó a enseñar el servidor'}`);
  for (const s of r.timeline) console.log(`      ${(s.at / 1000).toFixed(1)} s ${s.seen ? '[servidor]' : ''} ${s.text}`);
  for (const e of r.errors) console.log(`      error: ${e}`);
}

/** Lo nuevo de un lado, apartado para comparar el resto. */
function without(all, keys, test) {
  const copy = structuredClone(all);
  for (const k of Object.keys(copy)) if (keys.some((x) => k.endsWith(x)) && Array.isArray(copy[k])) copy[k] = copy[k].filter((x) => !test(x));
  return copy;
}

/** Sin lo de Iván en los dos lados, ni lo que cambia porque vuelve. */
function sinIvan(all) {
  const copy = structuredClone(all);
  for (const x of copy.inbox) {
    delete x.last;
    delete x.unread;
  }
  const copy2 = without(copy, [''], isIvan);
  for (const [k, v] of Object.entries(copy2)) {
    if (k.endsWith(': wiki')) for (const w of v) delete w.need;
    if (k.startsWith('artículo ')) delete v.need;
  }
  return copy2;
}

let chrome;
const people = {};
// Iván va aparte: su perfil no se compara.
let ivan;
let ivanId;
const isIvan = (x) => JSON.stringify(x).includes(ivanId) || JSON.stringify(x).includes('Iván');
try {
  await new Promise((ok, no) => server.once('error', no).listen(0, '127.0.0.1', ok));
  chrome = await launch();

  console.log('Con la versión publicada:');
  for (const h of [A, B, C, D, E, G, H]) people[h] = await person(chrome, h);
  const { [A]: ana, [B]: beto } = people;
  const at = await fill(ana, beto, people[C]);
  const server_ = at.chat;
  // Un poco más de tablero: un trazo, un rectángulo y una imagen.
  await ana.call('boardPut', {
    ...at,
    items: [
      { id: 'a0112233445566778899aabbccddeeff', data: JSON.stringify({ t: 'pen', x: 20, y: 40, w: 60, h: 30, pts: [0, 0, 20, 10, 40, 25, 60, 30], color: '#f07178', size: 4, z: 2 }) },
      { id: 'b0112233445566778899aabbccddeeff', data: JSON.stringify({ t: 'rect', x: 120, y: 40, w: 80, h: 50, color: '#7fb4f0', size: 3, z: 3 }) },
      { id: 'c0112233445566778899aabbccddeeff', data: JSON.stringify({ t: 'image', x: 220, y: 40, w: 32, h: 32, src: `data:image/png;base64,${PNG}`, color: '#f1f4f7', size: 1, z: 4 }) },
    ],
  });
  // Beto, administrador.
  await ana.call('setAdmin', { server: server_, id: (await beto.call('me')).id, on: true });
  // Dani entra, escribe y se va.
  await join_(people[D], ana, server_, 'Dani Prueba');
  await until('que Dani vea los canales', async () => (await people[D].call('channels', { server: server_ })).some((c) => c.id === at.channel));
  await people[D].call('sendMessage', { ...at, text: 'De Dani' });
  await until('que llegue lo de Dani', async () => find(await all(ana, at.chat, at.channel), 'De Dani'));
  await people[D].call('leaveServer', { server: server_ });
  const daniId = (await people[D].call('me')).id;
  await until('que Dani salga', async () => !(await ids(ana, server_)).includes(daniId));
  // Eva entra, escribe, la expulsan y vuelve.
  await join_(people[E], ana, server_, 'Eva Prueba');
  await until('que Eva vea los canales', async () => (await people[E].call('channels', { server: server_ })).some((c) => c.id === at.channel));
  await people[E].call('sendMessage', { ...at, text: 'De Eva, antes' });
  await until('que llegue lo de Eva', async () => find(await all(ana, at.chat, at.channel), 'De Eva, antes'));
  const evaId = (await people[E].call('me')).id;
  await ana.call('expelMember', { server: server_, id: evaId });
  await until('que Eva salga', async () => !(await inServer(people[E], server_)));
  await accept(people[E], ana, server_, 'Eva Prueba');
  await until('que Eva vuelva', async () => (await ids(ana, server_)).includes(evaId));
  await until('que Eva vea los canales otra vez', async () => (await people[E].call('channels', { server: server_ })).some((c) => c.id === at.channel));
  // Que ella misma se vea dentro otra vez (los canales los conserva de antes).
  await until('que Eva se vea dentro', async () => (await ids(people[E], server_)).includes(evaId));
  await people[E].call('sendMessage', { ...at, text: 'De Eva, después' });
  await until('que llegue lo de Eva después', async () => find(await all(ana, at.chat, at.channel), 'De Eva, después'));
  // Hugo entra (se le expulsará con las dos versiones a la vez).
  await join_(people[H], ana, server_, 'Hugo Prueba');
  // Escenario 2 de la revisión: Iván entra, escribe y sale con la publicada.
  ivan = await person(chrome, I);
  await join_(ivan, ana, server_, 'Iván Prueba');
  ivanId = (await ivan.call('me')).id;
  await ivan.call('sendMessage', { ...at, text: 'De Iván, antes' });
  await until('que llegue lo de Iván', async () => find(await all(ana, at.chat, at.channel), 'De Iván, antes'));
  await ivan.call('leaveServer', { server: server_ });
  await until('que Ana y Beto vean salir a Iván', async () =>
    !(await ids(ana, server_)).includes(ivanId) && !(await ids(beto, server_)).includes(ivanId));
  // Borradores antes de actualizar.
  const dm = (await ana.call('contacts'))[0].chat;
  await ana.call('setDraft', { ...at, text: 'A medias en ideas', caret: 3 });
  await ana.call('setDraft', { chat: dm, text: 'A medias con Beto', caret: 0 });
  await beto.call('setDraft', { ...at, text: 'Lo de Beto a medias', caret: 5 });
  await until('que a Beto le llegue todo lo de Eva', async () => find(await all(beto, at.chat, at.channel), 'De Eva, después'));
  await sleep(3000);
  // Cerrar y abrir: cuenta lo guardado.
  for (const h of Object.keys(people)) await people[h].close();
  for (const h of Object.keys(people)) people[h] = await person(chrome, h);
  const before = {};
  for (const h of Object.keys(people)) before[h] = await read(people[h]);
  check('los perfiles de la publicada están llenos', [
    before[A]['Servidor de prueba #largo: entero'].length === MANY || 'falta el canal largo',
    before[A]['Servidor de prueba #ideas: board'].length === 4 || `tablero con ${before[A]['Servidor de prueba #ideas: board'].length}`,
    before[A].drafts.length === 2 || 'faltan borradores de Ana',
    before[B].drafts.length === 1 || 'falta el borrador de Beto',
    before[D].servers.length === 0 || 'Dani sigue dentro',
    before[E].servers.length === 1 || 'Eva no volvió',
    before[C].servers.length === 0 || 'Carla sigue dentro',
  ].filter((x) => x !== true));
  writeFileSync(join(shots, 'antes.json'), JSON.stringify(before, null, 1));

  if (process.env.MEDIR) {
    // Cada muestra: copia del perfil lleno, Chrome recién abierto y el equipo
    // en reposo. Así cada una es de verdad la primera apertura.
    for (const h of Object.keys(people)) await people[h].close();
    await ivan.close();
    await sleep(3000);
    await chrome.close();
    const { cpSync } = await import('node:fs');
    const cpu = () => readFileSync('/proc/stat', 'utf8').split('\n')[0].trim().split(/\s+/).slice(1).map(Number);
    const busy = async (ms) => {
      const a = cpu();
      await sleep(ms);
      const b = cpu();
      const d = b.map((x, i) => x - a[i]);
      return Math.round(100 * (1 - (d[3] + d[4]) / d.slice(0, 8).reduce((x, y) => x + y, 0)));
    };
    const full = join(work, 'lleno');
    cpSync(join(work, 'chrome'), full, { recursive: true });
    console.log('Primera apertura en frío (ocupado: CPU en los 5 s de antes):');
    for (const k of [1, 2, 3]) for (const h of [A, B, E]) for (const [v, dist] of [['publicada', oldDist], ['nueva', newDist]]) {
      rmSync(join(work, 'chrome'), { recursive: true, force: true });
      cpSync(full, join(work, 'chrome'), { recursive: true });
      rmSync(join(work, 'chrome', 'DevToolsActivePort'), { force: true });
      serving[h] = dist;
      chrome = await launch();
      let b = await busy(5000);
      for (let i = 0; b > 15 && i < 24; i++) b = await busy(5000);
      const times = [];
      for (const vez of [1, 2]) {
        const t0 = Date.now();
        const page = await open(chrome, `http://${h}:${server.address().port}/`);
        let ready = null;
        while (!ready && Date.now() - t0 < 90000) {
          if (await page.run('document.body?.innerText.includes("Servidor de prueba") ?? false').catch(() => false)) ready = Date.now() - t0;
          else await sleep(50);
        }
        times.push(ready);
        await page.close();
        await sleep(3000);
      }
      console.log(`    ${NAMES[h]}, ${v}, ${k}: ${times[0]} ms; al volver a abrir ${times[1]} ms (ocupado ${b} %)`);
      await chrome.close();
    }
    chrome = await launch();
    throw new Error('solo medía');
  }
  console.log('Ana pasa a la nueva, cortando a medias:');
  for (const h of Object.keys(people)) if (h === A) await people[h].close();
  // Con Ana cerrada, Beto (publicada) vuelve a invitar a Iván, que escribe.
  await join_(ivan, people[B], server_, 'Iván Prueba');
  await ivan.call('sendMessage', { ...at, text: 'De Iván, al volver' });
  await until('que a Beto le llegue lo de Iván al volver', async () =>
    find(await all(people[B], at.chat, at.channel), 'De Iván, al volver'));
  serving[A] = newDist;
  for (const cut of [400, 1500]) {
    await openUi(chrome, A, `ana-corte-${cut}`, cut);
    console.log(`    cerrada a los ${cut} ms`);
  }
  const anaUi = await openUi(chrome, A, 'ana-tras-cortes');
  report('Ana, tras dos cortes', anaUi);
  people[A] = await person(chrome, A);
  const anaAfter = await read(people[A]);
  check('el perfil de Ana está entero tras cortar la actualización', lost(sinIvan(before[A]), sinIvan(anaAfter)));
  const porLeer = (all) => all.inbox.find((x) => x.channelName === 'ideas')?.unread ?? 0;
  check('a Ana no se le pierde nada por leer', porLeer(anaAfter) >= porLeer(before[A]) ? [] : [`${porLeer(before[A])} → ${porLeer(anaAfter)}`]);
  // Con Iván dentro otra vez hay un miembro más, y cambian los votos que pide la wiki.
  const votos = (all) => all['Servidor de prueba #ideas: wiki'].map((w) => w.need);
  console.log(`    votos de la wiki: ${votos(before[A])} → ${votos(anaAfter)}; miembros: ${before[A]['Servidor de prueba: miembros'].length} → ${anaAfter['Servidor de prueba: miembros'].length}`);
  // Ana, al abrir la nueva, fija la salida de Iván sin haber visto que
  // volvió: Iván sigue dentro y lo que escribió al volver cuenta.
  const seguir = async (cuando) => {
    const linea = [];
    for (const [quien, p] of [['Ana', people[A]], ['Beto', people[B]], ['Iván', ivan]]) {
      const m = await all(p, at.chat, at.channel);
      const gente = await p.call('members', { server: server_ });
      const chats = await p.call('contacts');
      linea.push(`${quien}: ve a Iván ${gente.some((x) => x.id === ivanId)}, lo que escribió ${!!find(m, 'De Iván, al volver')}, conectados ${JSON.stringify([...gente, ...chats].filter((x) => x.online).map((x) => x.name))}`);
    }
    console.log(`    ${cuando}: ${linea.join(' | ')}`);
  };
  const desde = Date.now();
  while (Date.now() - desde < 80_000) {
    await seguir(`${Math.round((Date.now() - desde) / 1000)} s`);
    if ((await ids(people[A], server_)).includes(ivanId)) break;
    await sleep(8000);
  }
  await until('que Ana vea a Iván dentro con lo que escribió al volver', async () =>
    (await ids(people[A], server_)).includes(ivanId) && find(await all(people[A], at.chat, at.channel), 'De Iván, al volver'), 90)
    .catch((e) => console.log(`  ${e.message}`));
  await sleep(3000);
  check('Iván sigue dentro para Ana y Beto tras fijar Ana su salida', [
    (await ids(people[A], server_)).includes(ivanId) || 'Ana lo echa',
    (await ids(people[B], server_)).includes(ivanId) || 'Beto lo echa',
    (await inServer(ivan, server_)) || 'Iván se ve fuera',
    !!find(await all(people[A], at.chat, at.channel), 'De Iván, antes') || 'falta lo de antes',
  ].filter((x) => x !== true));

  // Con vueltas, solo este paso: Iván sale, vuelve con Ana cerrada y ella abre con cortes.
  // Con tope de tiempo: la máquina corta a los 25 minutos y no guardaría nada.
  let hechas = 0;
  for (let vuelta = 1; vuelta <= VUELTAS && performance.now() < 18 * 60_000; vuelta++) {
    await ivan.call('leaveServer', { server: server_ });
    await until('que Ana y Beto vean salir a Iván', async () =>
      !(await ids(people[A], server_)).includes(ivanId) && !(await ids(people[B], server_)).includes(ivanId));
    await people[A].close();
    await join_(ivan, people[B], server_, 'Iván Prueba');
    const texto = `De Iván, vuelta ${vuelta}`;
    await ivan.call('sendMessage', { ...at, text: texto });
    await until('que a Beto le llegue', async () => find(await all(people[B], at.chat, at.channel), texto));
    for (const cut of [400, 1500]) await openUi(chrome, A, `ana-corte-${cut}`, cut);
    await openUi(chrome, A, 'ana-tras-cortes');
    people[A] = await person(chrome, A);
    const t0 = Date.now();
    let ok = false;
    for (let dicho = 0; !ok && Date.now() - t0 < 240_000; await sleep(1000)) {
      const m = await all(people[A], at.chat, at.channel);
      const gente = await people[A].call('members', { server: server_ });
      const [dentro, llego] = [gente.some((x) => x.id === ivanId), !!find(m, texto)];
      ok = dentro && llego;
      const s = Math.round((Date.now() - t0) / 1000);
      if (ok || s >= dicho) {
        dicho = s + 15;
        const conectados = [...gente, ...(await people[A].call('contacts'))].filter((x) => x.online).map((x) => x.name);
        console.log(`    vuelta ${vuelta}, ${s} s: Ana ve a Iván ${dentro}, su mensaje ${llego}, conectados ${JSON.stringify(conectados)}`);
      }
    }
    hechas++;
    check(`vuelta ${vuelta}`, ok ? [] : ['Ana sigue sin verlo a los 240 s']);
  }
  if (VUELTAS) {
    // Quedarse sin tiempo no es haberlo comprobado.
    check(`${hechas} vueltas de ${VUELTAS}`, hechas ? [] : ['no dio tiempo a ninguna']);
    await chrome.close();
    process.exit(failed ? 1 : 0);
  }

  console.log('Las dos versiones a la vez (Ana nueva; Beto, Eva, Gus y Hugo publicada):');
  const P = people;
  await P[A].call('sendMessage', { ...at, text: 'Desde la nueva' });
  await until('que a Beto le llegue desde la nueva', async () => find(await all(P[B], at.chat, at.channel), 'Desde la nueva'));
  await P[B].call('sendMessage', { ...at, text: 'Desde la publicada' });
  await until('que a Ana le llegue desde la publicada', async () => find(await all(P[A], at.chat, at.channel), 'Desde la publicada'));
  await P[A].call('boardPut', { ...at, items: [{ id: 'd0112233445566778899aabbccddeeff', data: JSON.stringify({ t: 'text', x: 10, y: 120, w: 100, h: 20, text: 'Desde la nueva', color: '#f5d76e', size: 16, z: 5 }) }] });
  await P[B].call('boardPut', { ...at, items: [{ id: 'e0112233445566778899aabbccddeeff', data: JSON.stringify({ t: 'ellipse', x: 10, y: 160, w: 40, h: 40, color: '#9fd0ab', size: 2, z: 6 }) }] });
  await until('que los dos vean los dos dibujos', async () =>
    (await P[A].call('board', at)).length === 6 && (await P[B].call('board', at)).length === 6, 60);
  // Gus entra con una invitación de Beto (publicada, administrador) y se va.
  await join_(P[G], P[B], server_, 'Gus Prueba');
  const gusId = (await P[G].call('me')).id;
  await until('que Ana vea a Gus', async () => (await ids(P[A], server_)).includes(gusId));
  await until('que Gus vea los canales', async () => (await P[G].call('channels', { server: server_ })).some((c) => c.id === at.channel));
  await until('que Gus se vea dentro', async () => (await ids(P[G], server_)).includes(gusId));
  await P[G].call('sendMessage', { ...at, text: 'De Gus' });
  await until('que a Ana le llegue lo de Gus', async () => find(await all(P[A], at.chat, at.channel), 'De Gus'));
  await P[G].call('leaveServer', { server: server_ });
  await until('que Ana y Beto vean salir a Gus', async () =>
    !(await ids(P[A], server_)).includes(gusId) && !(await ids(P[B], server_)).includes(gusId));
  // Ana veta a Eva y levanta el veto; Eva vuelve con una invitación de Beto.
  await P[A].call('banMember', { server: server_, id: evaId });
  await until('que Eva quede fuera para todos', async () =>
    !(await inServer(P[E], server_)) && !(await ids(P[B], server_)).includes(evaId) && !(await ids(P[A], server_)).includes(evaId));
  await until('que Beto vea el veto', async () => JSON.stringify(await P[B].call('bans', { server: server_ })).includes(evaId));
  await P[A].call('unbanMember', { server: server_, id: evaId });
  await until('que Beto vea levantado el veto', async () => !JSON.stringify(await P[B].call('bans', { server: server_ })).includes(evaId));
  await accept(P[E], P[B], server_, 'Eva Prueba');
  await until('que Eva vuelva para Ana y Beto', async () =>
    (await ids(P[A], server_)).includes(evaId) && (await ids(P[B], server_)).includes(evaId), 180);
  // Ana expulsa a Hugo.
  const hugoId = (await P[H].call('me')).id;
  await P[A].call('expelMember', { server: server_, id: hugoId });
  await until('que Hugo quede fuera para todos', async () =>
    !(await inServer(P[H], server_)) && !(await ids(P[B], server_)).includes(hugoId));
  await sleep(4000);
  const same2 = [];
  const [ma, mb, me_] = [await ids(P[A], server_), await ids(P[B], server_), await ids(P[E], server_)];
  if (JSON.stringify(ma) !== JSON.stringify(mb)) same2.push(`miembros Ana ${ma.length} / Beto ${mb.length}`);
  if (JSON.stringify(ma) !== JSON.stringify(me_)) same2.push(`miembros Ana ${ma.length} / Eva ${me_.length}`);
  const [ba, bb] = [await P[A].call('bans', { server: server_ }), await P[B].call('bans', { server: server_ })];
  if (JSON.stringify(ba) !== JSON.stringify(bb)) same2.push(`vetos distintos: ${JSON.stringify(ba)} / ${JSON.stringify(bb)}`);
  const texts = async (p) => (await history(p, at)).map((m) => `${m.text}`).sort();
  const [ta, tb] = [await texts(P[A]), await texts(P[B])];
  if (JSON.stringify(ta) !== JSON.stringify(tb)) same2.push(`mensajes de #ideas distintos: ${ta.filter((t) => !tb.includes(t))} / ${tb.filter((t) => !ta.includes(t))}`);
  check('las dos versiones ven lo mismo', same2);

  console.log('Iván (ya con la nueva) sale, y Beto (publicada) lo vuelve a invitar:');
  await ivan.close();
  serving[I] = newDist;
  ivan = await person(chrome, I);
  await until('que Iván siga dentro con la nueva', async () => (await ids(ivan, server_)).includes(ivanId));
  await ivan.call('leaveServer', { server: server_ });
  await until('que Ana y Beto vean salir a Iván otra vez', async () =>
    !(await ids(P[A], server_)).includes(ivanId) && !(await ids(P[B], server_)).includes(ivanId));
  const verIvan = async (when) => {
    const r = [
      (await ids(P[A], server_)).includes(ivanId),
      (await ids(P[B], server_)).includes(ivanId),
      await inServer(ivan, server_),
    ];
    console.log(`    ${when}: dentro para Ana ${r[0]}, para Beto ${r[1]}, para él mismo ${r[2]}`);
    return r;
  };
  const vuelve = async () => {
    try {
      await ivan.call('joinServer', { code: await P[B].call('createInvite', { server: server_ }) });
      console.log('    a Iván la invitación le entra');
    } catch (e) {
      console.log(`    a Iván la invitación le dice: ${e.message}`);
    }
    await sleep(8000);
  };
  await vuelve();
  await verIvan('invitado por Beto con la publicada');

  console.log('Beto (publicada) pasa a la nueva:');
  const betoBefore = await read(P[B]);
  await P[B].close();
  serving[B] = newDist;
  const betoUi = await openUi(chrome, B, 'beto-primera');
  report('Beto, primera vez', betoUi);
  const betoUi2 = await openUi(chrome, B, 'beto-segunda');
  report('Beto, segunda vez', betoUi2);
  P[B] = await person(chrome, B);
  const betoAfter = await read(P[B]);
  check('el perfil de Beto está entero', lost(sinIvan(betoBefore), sinIvan(betoAfter)));
  check('a Beto no se le pierde nada por leer', porLeer(betoAfter) >= porLeer(betoBefore) ? [] : [`${porLeer(betoBefore)} → ${porLeer(betoAfter)}`]);
  await sleep(5000);
  await verIvan('Beto ya con la nueva, sin invitarlo otra vez');
  await vuelve();
  const otra = await verIvan('invitado otra vez por Beto con la nueva');
  if (!otra.every(Boolean)) {
    for (let k = 1; k <= 6; k++) {
      await sleep(20000);
      if ((await verIvan(`${k * 20} s después`)).every(Boolean)) break;
    }
    await ivan.close();
    ivan = await person(chrome, I);
    await sleep(30000);
    await verIvan('30 s después de recargar Iván');
    if (await inServer(ivan, server_)) await ivan.call('leaveServer', { server: server_ }).catch((e) => console.log(`    salir le dice: ${e.message}`));
    await sleep(3000);
    await vuelve();
    await verIvan('sale otra vez de lo que ve y lo invitan de nuevo');
  }
  check('Iván vuelve con una invitación de la nueva', otra.every(Boolean) ? [] : [JSON.stringify(otra)]);

  console.log('Los demás pasan a la nueva:');
  for (const h of [C, D, E, G, H]) {
    const b = await read(P[h]);
    await P[h].close();
    serving[h] = newDist;
    P[h] = await person(chrome, h);
    check(`el perfil de ${NAMES[h]} está entero`, lost(b, await read(P[h])));
  }
  await sleep(3000);
  const fin = [];
  const ref = await ids(P[A], server_);
  for (const h of [B, E]) if (JSON.stringify(await ids(P[h], server_)) !== JSON.stringify(ref)) fin.push(`${NAMES[h]} ve otros miembros`);
  for (const h of [C, D, G, H]) if (await inServer(P[h], server_)) fin.push(`${NAMES[h]} está dentro`);
  if (JSON.stringify(await P[A].call('bans', { server: server_ })) !== JSON.stringify(await P[B].call('bans', { server: server_ }))) fin.push('vetos distintos');
  const [fa, fb] = [await P[A].call('board', at), await P[B].call('board', at)];
  if (JSON.stringify(fa) !== JSON.stringify(fb)) fin.push('tableros distintos');
  console.log(`    miembros: ${ref.length} (${Object.entries(NAMES).filter(([h]) => h).length} personas en la prueba)`);
  check('todos con la nueva acaban igual', fin);
  writeFileSync(join(shots, 'despues.json'), JSON.stringify({ ana: anaAfter, beto: betoAfter }, null, 1));
} catch (e) {
  failed++;
  console.error(`✗ ${e.message}`);
} finally {
  await chrome?.close();
  server.closeAllConnections();
  server.close();
}
console.log(`Perfiles y capturas en ${work}`);
console.log(failed ? 'HAY PROBLEMAS.' : 'Todo bien.');
process.exit(failed ? 1 : 0);
