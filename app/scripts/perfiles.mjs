// Comprueba que un perfil creado con una versión anterior de la web se abre con
// la nueva sin perder nada. Hay que pasarla antes de publicar: los datos solo
// están en el navegador de cada persona y no hay copia.
//
//     node scripts/perfiles.mjs <dist de la anterior> <dist de la nueva> [carpeta]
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
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const [oldDist, newDist, out] = process.argv.slice(2).map((p) => resolve(p));
for (const dist of [oldDist, newDist]) {
  if (!dist || !existsSync(join(dist, 'index.html'))) {
    console.error('uso: node scripts/perfiles.mjs <dist anterior> <dist nueva> [carpeta]');
    process.exit(2);
  }
}
const work = mkdtempSync(join(tmpdir(), 'friendzz-perfiles-'));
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
const serving = { localhost: oldDist, '127.0.0.1': oldDist, 'carla.localhost': oldDist };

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
      throw new Error(`${cmd}: ${e.message}`);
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
  for (const cmd of ['me', 'contacts', 'servers', 'inbox', 'stickerPacks', 'gifs']) all[cmd] = await p.call(cmd);
  all.security = await p.call('security');
  const places = all.contacts.map((c) => [c.name, c.chat, undefined]);
  places.push(['notas', await p.call('notes'), undefined]);
  for (const s of all.servers) {
    const server = s.id;
    // Salen primero los conectados: aquí, siempre en el mismo orden.
    all[`${s.name}: miembros`] = (await p.call('members', { server })).sort((a, b) => (a.id < b.id ? -1 : 1));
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
  // Un adjunto que acaba de llegar entre una lectura y otra no es una pérdida.
  if (path.endsWith('› ready') && after === true) return [];
  if (before === null || typeof before !== 'object') return before === after ? [] : [path];
  if (after === null || typeof after !== 'object') return [path];
  if (Array.isArray(before) && before.length !== after.length) return [`${path} (${before.length} → ${after.length})`];
  return Object.keys(before).flatMap((k) =>
    LIVE.has(k) && path !== 'me' ? [] : lost(before[k], after[k], path ? `${path} › ${k}` : k),
  );
}

// ── La prueba ───────────────────────────────────────────────────────────

let failed = 0;
function check(what, problems) {
  if (problems.length) failed++;
  console.log(`${problems.length ? '✗' : '✓'} ${what}`);
  for (const p of problems.slice(0, 20)) console.log(`    ${p}`);
}

const A = 'localhost';
const B = '127.0.0.1';
const C = 'carla.localhost';
let chrome;

/** Todos ya usan la nueva: ¿sirve la anterior si hubiera que volver a ella? */
async function vuelta() {
  const people = { ana: A, beto: B, carla: C };
  let p = { beto };
  const abre = async (dist) => {
    for (const x of Object.values(p)) await x.close();
    p = {};
    await sleep(2000);
    for (const [name, host] of Object.entries(people)) {
      serving[host] = dist[name] ?? dist;
      p[name] = await person(chrome, host);
    }
  };
  const lee = async () => {
    const out = {};
    for (const name of Object.keys(people)) out[name] = await read(p[name]);
    return out;
  };
  const llega = (name, text) => until(`que a ${name} le llegue «${text}»`, async () => find(await all(p[name], at.chat, at.channel), text));
  const compara = (titulo, a, b) => {
    for (const name of Object.keys(people)) check(`${titulo}: el perfil de ${name} está entero`, lost(a[name], b[name]));
  };

  console.log('Con la nueva, Carla vuelve, sale y vuelve otra vez:');
  await abre(newDist);
  const id = (await p.carla.call('me')).id;
  const dentro = async (name) => (await p[name].call('members', { server: at.chat })).some((m) => m.id === id);
  const entra = async () => {
    await p.carla.call('joinServer', { code: await p.ana.call('createInvite', { server: at.chat }) }).catch((e) => {
      if (!/se completará/.test(e.message)) throw e;
    });
    await until('que todos vean dentro a Carla', async () => (await dentro('ana')) && (await dentro('beto')) && (await dentro('carla')), 180);
  };
  await entra();
  await p.carla.call('sendMessage', { ...at, text: 'De Carla, al volver' });
  await llega('ana', 'De Carla, al volver');
  await p.carla.call('leaveServer', { server: at.chat });
  await until('que vean salir a Carla', async () => !(await dentro('ana')) && !(await dentro('beto')));
  await entra();
  for (const name of ['ana', 'beto', 'carla']) await p[name].call('sendMessage', { ...at, text: `Con la nueva, ${name}` });
  for (const de of ['ana', 'beto', 'carla']) for (const a of ['ana', 'beto', 'carla']) await llega(a, `Con la nueva, ${de}`);
  // Ana borra con la nueva un servidor en el que también está Beto.
  await p.ana.call('createServer', { name: 'De usar y borrar' });
  const borrado = (await p.ana.call('servers')).find((s) => s.name === 'De usar y borrar').id;
  await p.beto.call('joinServer', { code: await p.ana.call('createInvite', { server: borrado }) }).catch((e) => {
    if (!/se completará/.test(e.message)) throw e;
  });
  await until('que Beto entre en el otro servidor', async () => (await p.ana.call('members', { server: borrado })).length === 2 && (await p.beto.call('servers')).some((s) => s.id === borrado), 180);
  await p.ana.call('deleteServer', { server: borrado });
  const quedan = async () => {
    const out = [];
    for (const name of ['ana', 'beto']) if ((await p[name].call('servers')).some((s) => s.id === borrado)) out.push(`${name} aún lo ve`);
    return out;
  };
  await until('que desaparezca para los dos', async () => !(await quedan()).length);
  await sleep(5000);
  await abre(newDist);
  const nueva = await lee();

  console.log('Todos vuelven a la anterior:');
  await abre(oldDist);
  const anterior = await lee();
  compara('de vuelta en la anterior', nueva, anterior);
  check('de vuelta, el servidor borrado con la nueva no reaparece', await quedan());
  for (const name of ['ana', 'beto', 'carla']) await p[name].call('sendMessage', { ...at, text: `De vuelta, ${name}` });
  for (const de of ['ana', 'beto', 'carla']) for (const a of ['ana', 'beto', 'carla']) await llega(a, `De vuelta, ${de}`);
  check('de vuelta, los tres se escriben', []);
  chrome.errors.length = 0;
  await p.ana.close();
  delete p.ana;
  const ui = await open(chrome, `http://${A}:${server.address().port}/`);
  const seen = await until('que la interfaz enseñe el servidor', () =>
    ui.run('document.body.innerText.includes("Servidor de prueba") || [...document.querySelectorAll("button")].some((b) => (b.ariaLabel ?? b.title).includes("Servidor de prueba"))'),
  30).catch(() => false);
  check('de vuelta, la interfaz anterior abre el perfil', [...(seen ? [] : ['no aparece el servidor']), ...chrome.errors]);
  await ui.close();
  // La versión anterior no espera a que la pestaña cerrada suelte los datos.
  await sleep(5000);

  console.log('Unos en la anterior y otros en la nueva:');
  await abre({ ana: oldDist, beto: newDist, carla: oldDist });
  for (const name of ['ana', 'beto', 'carla']) await p[name].call('sendMessage', { ...at, text: `Mezclados, ${name}` });
  for (const de of ['ana', 'beto', 'carla']) for (const a of ['ana', 'beto', 'carla']) await llega(a, `Mezclados, ${de}`);
  check('mezclados, los tres se escriben', []);
  await sleep(3000);

  console.log('Y otra vez todos en la nueva:');
  const antes = await lee();
  await abre(newDist);
  await sleep(10_000);
  const final = await lee();
  compara('otra vez en la nueva', antes, final);
  check('otra vez en la nueva, el servidor borrado sigue sin salir', await quedan());
  check('otra vez en la nueva, todos ven a los mismos', ['beto', 'carla'].filter((n) => {
    const ids = (x) => JSON.stringify(final[x]['Servidor de prueba: miembros']?.map((m) => m.id));
    return ids(n) !== ids('ana');
  }));
  if (out) writeFileSync(join(out, 'vuelta.json'), JSON.stringify({ nueva, anterior, antes, final }, null, 1));
  for (const x of Object.values(p)) await x.close();
}

let at, beto;
try {
  await new Promise((ok, no) => server.once('error', no).listen(0, '127.0.0.1', ok));
  chrome = await launch();

  console.log('Con la versión anterior:');
  let ana = await person(chrome, A);
  beto = await person(chrome, B);
  let carla = await person(chrome, C);
  at = await fill(ana, beto, carla);
  await sleep(3000);
  // Se cierra y se vuelve a abrir: cuenta lo guardado, no lo que hay en memoria.
  await ana.close();
  await beto.close();
  await carla.close();
  ana = await person(chrome, A);
  beto = await person(chrome, B);
  carla = await person(chrome, C);
  const before = { ana: await read(ana), beto: await read(beto), carla: await read(carla) };
  check(
    'los perfiles están llenos',
    [
      before.ana.contacts.length === 1 || 'faltan contactos',
      before.ana['contenido de datos.bin'] === BIG || 'falta el archivo',
      before.ana['Servidor de prueba #ideas: mensajes'].length >= 5 || 'faltan mensajes',
      before.ana['Servidor de prueba #ideas: board'].length === 1 || 'falta el tablero',
      before.ana['Servidor de prueba #ideas: calendar'].length === 1 || 'falta el calendario',
      before.ana['notas: mensajes'].length === 1 || 'faltan las notas',
      before.ana['Servidor de prueba #largo: entero'].length === MANY || 'falta parte del canal largo',
      before.beto['Servidor de prueba #largo: entero'].length === MANY || 'a Beto le falta parte del canal largo',
      before.carla.servers.length === 0 || 'Carla sigue en el servidor',
    ].filter((x) => x !== true),
  );

  console.log('Ana pasa a la nueva y Beto sigue en la anterior:');
  await ana.close();
  serving[A] = newDist;
  ana = await person(chrome, A);
  let t = Date.now();
  await ana.close();
  ana = await person(chrome, A);
  console.log(`    (abrir el perfil grande: ${((Date.now() - t) / 1000).toFixed(1)} s)`);
  const after = { ana: await read(ana) };
  check('el perfil de Ana está entero', lost(before.ana, after.ana));
  await ana.call('sendMessage', { ...at, text: 'Desde la nueva' });
  await until('que a Beto le llegue desde la nueva', async () => find(await all(beto, at.chat, at.channel), 'Desde la nueva'));
  await beto.call('sendMessage', { ...at, text: 'Desde la anterior' });
  await until('que a Ana le llegue desde la anterior', async () => find(await all(ana, at.chat, at.channel), 'Desde la anterior'));
  check('las dos versiones se escriben', []);
  // Lo que la anterior no conoce lo guarda sin entenderlo.
  await ana.call('createChannel', { server: at.chat, name: 'cine', kind: 'video' });
  await ana.call('wikiAdd', { ...at, title: 'Una skill', text: 'Pasos', kind: 'skill' });
  await ana.call('sendMessage', { ...at, text: 'Después de lo nuevo' });
  await until('que a Beto le llegue lo de después', async () => find(await all(beto, at.chat, at.channel), 'Después de lo nuevo'));

  console.log('Beto también pasa a la nueva:');
  before.beto = await read(beto);
  await beto.close();
  serving[B] = newDist;
  beto = await person(chrome, B);
  after.beto = await read(beto);
  const news = [
    after.beto['Servidor de prueba: canales'].some((c) => c.name === 'cine' && c.kind === 'video') || 'falta el canal de vídeo',
    after.beto['Servidor de prueba #ideas: wiki'].some((a) => a.title === 'Una skill' && a.kind === 'skill') || 'falta la skill',
    !(await beto.call('outdated')) || 'sigue diciendo que la versión es antigua',
  ].filter((x) => x !== true);
  // Lo nuevo aparece de más: se aparta para comparar el resto.
  for (const [k, title] of [['canales', 'cine'], ['#ideas: wiki', 'Una skill']]) {
    const key = Object.keys(after.beto).find((x) => x.startsWith('Servidor de prueba') && x.endsWith(k));
    for (const side of [before.beto, after.beto]) side[key] = side[key].filter((x) => (x.name ?? x.title) !== title);
  }
  check('el perfil de Beto está entero', lost(before.beto, after.beto));
  check('Beto recibe lo que su versión anterior no entendía', news);

  await carla.close();
  serving[C] = newDist;
  carla = await person(chrome, C);
  after.carla = await read(carla);
  check('el perfil de Carla, expulsada, está entero', lost(before.carla, after.carla));
  await carla.close();

  // Que la actualización se quede hecha, y no solo en memoria.
  const dm = after.ana.contacts[0].chat;
  await ana.call('setDraft', { ...at, text: 'A medias en ideas', caret: 3 });
  await ana.call('setDraft', { chat: dm, text: 'A medias con Beto', caret: 0 });
  const again = await read(ana);
  const drafts = await ana.call('drafts');
  await ana.close();
  ana = await person(chrome, A);
  check('sigue entero al recargar', lost(again, await read(ana)));
  check('guarda los borradores', [
    ...(drafts.length === 2 ? [] : ['no se guardaron los dos']),
    ...lost(drafts, await ana.call('drafts')),
  ]);

  // Quitar un servidor de la lista no borra nada, y se puede volver a ver.
  await ana.call('setServerHidden', { server: at.chat, on: true });
  await ana.close();
  ana = await person(chrome, A);
  const hidden = [
    !(await ana.call('servers')).length || 'sigue en la lista',
    (await ana.call('hiddenServers')).some((s) => s.id === at.chat) || 'no está entre los ocultos',
  ].filter((x) => x !== true);
  await ana.call('setServerHidden', { server: at.chat, on: false });
  check('un servidor oculto vuelve entero', [...hidden, ...lost(again, await read(ana))]);
  await ana.close();

  // Y con la interfaz de verdad.
  chrome.errors.length = 0;
  const page = await open(chrome, `http://${A}:${server.address().port}/`);
  const seen = await until('que la interfaz enseñe el servidor', () =>
    page.run('document.body.innerText.includes("Servidor de prueba") || [...document.querySelectorAll("button")].some((b) => (b.ariaLabel ?? b.title).includes("Servidor de prueba"))'),
  30).catch(() => false);
  await sleep(1500);
  check('la interfaz nueva abre el perfil', [...(seen ? [] : ['no aparece el servidor']), ...chrome.errors]);
  if (out) {
    mkdirSync(out, { recursive: true });
    const { data } = await page.send('Page.captureScreenshot', {});
    writeFileSync(join(out, 'interfaz.png'), Buffer.from(data, 'base64'));
    writeFileSync(join(out, 'datos.json'), JSON.stringify({ before, after }, null, 1));
  }
  await page.close();
  if (process.env.VUELTA) await vuelta();
} catch (e) {
  failed++;
  console.error(`✗ ${e.message}`);
} finally {
  await chrome?.close();
  server.closeAllConnections();
  server.close();
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
console.log(failed ? 'NO se puede publicar: hay perfiles que no se abren bien.' : 'Los perfiles anteriores se abren bien.');
process.exit(failed ? 1 : 0);
