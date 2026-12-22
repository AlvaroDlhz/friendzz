// Salir de un servidor con mucho historial y volver con una invitación: cuánto
// tarda, si se pierde algo de lo escrito mientras tanto y si todos acaban
// viendo lo mismo. Lo usan los recorridos `volver-*.mjs`, cada uno con unas
// versiones: `nuevas` dice quién lleva la de la rama; los demás, la de main.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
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
let MANY = 3000;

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

async function join_(p, inviter, server, name) {
  await p.call('setName', { name });
  try {
    await p.call('joinServer', { code: await inviter.call('createInvite', { server }) });
  } catch (e) {
    // Si no llega a quien invitó, la app lo completa sola cuando lo encuentra.
    if (!/se completará/.test(e.message)) throw e;
    console.log(`  (${name}: la entrada queda pendiente y se completa sola)`);
  }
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


export async function volver({ nuevas, invita, muchos = 3000, seActualiza }) {
  MANY = muchos;
  const v = (h) => (nuevas.includes(h) ? 'nueva' : 'main');
  const names = { [A]: 'Ana', [B]: 'Beto', [I]: 'Iván' };
  let chrome;
  try {
    await new Promise((ok, no) => server.once('error', no).listen(0, '127.0.0.1', ok));
    chrome = await launch();
    console.log(`Ana con la ${v(A)}, Beto con la ${v(B)}, Iván con la ${v(I)}; invita ${names[invita]}`);
    // Todo se crea con la de main, como en un servidor que ya existía.
    const P = {};
    for (const h of [A, B, C, I]) P[h] = await person(chrome, h);
    const at = await fill(P[A], P[B], P[C]);
    await P[C].close();
    await P[A].call('setAdmin', { server: at.chat, id: (await P[B].call('me')).id, on: true });
    await join_(P[I], P[A], at.chat, 'Iván Prueba');
    const ivan = (await P[I].call('me')).id;
    for (const h of nuevas) {
      await P[h].close();
      serving[h] = newDist;
      P[h] = await person(chrome, h);
    }
    const texts = async (h) => (await history(P[h], at)).map((m) => m.text);
    const wrote = [];
    const say = async (h, text) => {
      await P[h].call('sendMessage', { ...at, text });
      wrote.push(text);
    };
    await until('que estén conectados', async () => {
      await sleep(1000);
      return (await P[A].call('members', { server: at.chat })).filter((m) => m.online).length >= 3;
    });
    await say(I, 'Iván, antes de salir');
    await until('que llegue lo de antes', async () =>
      (await texts(A)).includes('Iván, antes de salir') && (await texts(B)).includes('Iván, antes de salir'), 180);

    for (const vuelta of [1, 2]) {
      console.log(`Vuelta ${vuelta}:`);
      await P[I].call('leaveServer', { server: at.chat });
      await until('que lo vean salir', async () =>
        !(await ids(P[A], at.chat)).includes(ivan) && !(await ids(P[B], at.chat)).includes(ivan));
      await say(A, `Ana, con Iván fuera ${vuelta}`);
      await say(B, `Beto, con Iván fuera ${vuelta}`);
      const code = await P[invita].call('createInvite', { server: at.chat });
      const t0 = Date.now();
      const s = () => `${String(Math.round((Date.now() - t0) / 1000)).padStart(4)} s`;
      let answer;
      P[I].call('joinServer', { code }).then(() => (answer = 'entra'), (e) => (answer = e.message.split('\n')[0]));
      const seen = {};
      const mark = (what) => { if (!seen[what]) { seen[what] = true; console.log(`  ${s()}  ${what}`); } };
      let during = false;
      let tried = 0;
      let refused = 0;
      const inside = async (h) => (await ids(P[h], at.chat).catch(() => [])).includes(ivan);
      await until('que todos lo vean dentro', async () => {
        if (answer) mark(`la invitación contesta: ${answer}`);
        if (await inServer(P[I], at.chat)) mark('Iván ve el servidor');
        for (const h of [A, B, I]) if (await inside(h)) mark(`${names[h]} ve dentro a Iván`);
        const s_ = (Date.now() - t0) / 1000;
        if (!during && s_ > 5) {
          during = true;
          await say(A, `Ana, mientras Iván entra ${vuelta}`);
          await say(B, `Beto, mientras Iván entra ${vuelta}`);
        }
        // Iván intenta escribir cada 10 s: o sale, o se lo dicen; lo que no
        // puede es darse por enviado y no llegar.
        if (!seen['Iván ve dentro a Iván'] && s_ > 6 + tried * 10) {
          const text = `Iván, intento ${vuelta}.${++tried}`;
          try {
            await say(I, text);
            mark(`Iván ya puede escribir`);
          } catch (e) {
            refused++;
            mark(`Iván escribe y le dice: ${e.message.split('\n')[0]}`);
          }
        }
        // Quien salió con la nueva no vuelve con un alta de la de main: hace
        // falta que quien invita se actualice y le invite otra vez.
        if (seActualiza && vuelta === 1 && !seen.actualizado && s_ > 60) {
          const dentro = [];
          for (const h of [A, B, I]) if (await inside(h)) dentro.push(names[h]);
          console.log(`  a los 60 s lo ven dentro: ${dentro.join(', ') || 'nadie'}`);
          await P[seActualiza].close();
          serving[seActualiza] = newDist;
          P[seActualiza] = await person(chrome, seActualiza);
          mark('actualizado');
          await until('que quien invita se reconecte', async () =>
            (await P[seActualiza].call('members', { server: at.chat })).some((m) => m.online && m.name === 'Ana Prueba'));
          const otra = await P[seActualiza].call('createInvite', { server: at.chat });
          P[I].call('joinServer', { code: otra }).then(() => mark('la segunda invitación entra'), (e) => mark(`la segunda invitación: ${e.message.split('\n')[0]}`));
        }
        return [A, B, I].every((h) => seen[`${names[h]} ve dentro a Iván`]);
      }, muchos > 1000 ? 420 : 240);
      console.log(`  ${s()}  dentro para todos (${refused} de ${tried} intentos rechazados con aviso)`);
      await say(I, `Iván, ya dentro ${vuelta}`);
      await say(A, `Ana, ya dentro ${vuelta}`);
      await say(B, `Beto, ya dentro ${vuelta}`);
      let faltan;
      await until('que nadie eche nada en falta', async () => {
        faltan = [];
        for (const h of [A, B, I]) {
          const has = await texts(h);
          for (const t of wrote) if (!has.includes(t)) faltan.push(`a ${names[h]} le falta «${t}»`);
        }
        return !faltan.length;
      }, 240).catch(() => {});
      console.log(`  ${s()}  todo entregado`);
      check(`vuelta ${vuelta}: no se pierde nada de lo escrito antes, durante y después`, faltan);
      // «De Carla» lo escribió alguien expulsado antes de que Iván entrara la
      // primera vez: no lo ve nunca, tampoco con todos en main.
      const lists = (await Promise.all([A, B, I].map(texts))).map((l) => l.filter((t) => t !== 'De Carla'));
      check(`vuelta ${vuelta}: los tres ven los mismos mensajes`, lists.every((l) => JSON.stringify([...l].sort()) === JSON.stringify([...lists[0]].sort())) ? [] : [`${lists.map((l) => l.length)}`]);
      for (const [i, h] of [A, B, I].entries()) {
        const falta = [...new Set(lists.flat())].filter((t) => !lists[i].includes(t));
        if (falta.length) console.log(`    ${names[h]} no ve: ${JSON.stringify(falta)}`);
      }
      const members = await Promise.all([A, B, I].map((h) => ids(P[h], at.chat)));
      check(`vuelta ${vuelta}: los tres ven a los mismos miembros`, members.every((m) => JSON.stringify(m) === JSON.stringify(members[0])) ? [] : [JSON.stringify(members.map((m) => m.length))]);
    }
  } catch (e) {
    failed++;
    console.error(`✗ ${e.message}`);
  } finally {
    await chrome?.close();
    server.closeAllConnections();
    server.close();
  }
  console.log(failed ? 'HAY PROBLEMAS.' : 'Todo bien.');
  process.exit(failed ? 1 : 0);
}
export { A as ANA, B as BETO, I as IVAN };

/**
 * La invitación de Eva, repetida: Ana la veta y levanta el veto, y Beto la
 * invita. Apunta si Beto estaba abierto y conectado, qué contesta la app y
 * cuándo entra. En las vueltas pares, si queda pendiente, Eva lo intenta otra
 * vez con la misma invitación; en las impares solo espera.
 */
export async function invitar({ nuevas, muchos, veces }) {
  MANY = muchos;
  const v = (h) => (nuevas.includes(h) ? 'nueva' : 'main');
  let chrome;
  const cuenta = { entra: 0, pendiente: 0, dentro: 0 };
  try {
    await new Promise((ok, no) => server.once('error', no).listen(0, '127.0.0.1', ok));
    chrome = await launch();
    console.log(`Ana (veta) con la ${v(A)}, Beto (invita) con la ${v(B)}, Eva (entra) con la ${v(E)}; ${muchos} mensajes`);
    const P = {};
    for (const h of [A, B, C, E]) P[h] = await person(chrome, h);
    const at = await fill(P[A], P[B], P[C]);
    await P[C].close();
    await P[A].call('setAdmin', { server: at.chat, id: (await P[B].call('me')).id, on: true });
    await join_(P[E], P[A], at.chat, 'Eva Prueba');
    const eva = (await P[E].call('me')).id;
    for (const h of nuevas) {
      await P[h].close();
      serving[h] = newDist;
      P[h] = await person(chrome, h);
    }
    const sees = async (h) => (await ids(P[h], at.chat).catch(() => [])).includes(eva);
    const betoOnline = async () => (await P[B].call('members', { server: at.chat })).some((m) => m.name === 'Ana Prueba' && m.online);
    await until('que Ana y Beto estén conectados', betoOnline);
    for (let n = 1; n <= veces; n++) {
      await P[A].call('banMember', { server: at.chat, id: eva });
      await until('que Eva quede fuera para todos', async () => !(await inServer(P[E], at.chat)) && !(await sees(A)) && !(await sees(B)));
      await until('que Beto vea el veto', async () => JSON.stringify(await P[B].call('bans', { server: at.chat })).includes(eva));
      await P[A].call('unbanMember', { server: at.chat, id: eva });
      await until('que Beto vea levantado el veto', async () => !JSON.stringify(await P[B].call('bans', { server: at.chat })).includes(eva));
      const code = await P[B].call('createInvite', { server: at.chat });
      const online = await betoOnline();
      const t0 = Date.now();
      const s = () => ((Date.now() - t0) / 1000).toFixed(1);
      const notes = [];
      let answer;
      const ask = (what) =>
        P[E].call('joinServer', { code }).then(
          () => { answer ??= 'entra'; notes.push(`${what}: entra a los ${s()} s`); },
          (e) => {
            answer ??= /se completará/.test(e.message) ? 'pendiente' : 'otro error';
            notes.push(`${what}: «${e.message.split('\n')[0].replace(/^.*Error: /, '')}» a los ${s()} s`);
          },
        );
      void ask('invitación');
      let slow = 0;
      let again = false;
      const when = {};
      const inside = await until('que Eva entre', async () => {
        const t = Date.now();
        await P[B].call('me');
        slow = Math.max(slow, Date.now() - t);
        for (const [h, name] of [[A, 'Ana'], [B, 'Beto'], [E, 'Eva']]) if (!when[name] && (await sees(h))) when[name] = `${name} ${s()} s`;
        if (answer === 'pendiente' && !again && n % 2 === 0) {
          again = true;
          void ask('segundo intento');
        }
        return Object.keys(when).length === 3 && answer;
      }, muchos > 1000 ? 300 : 120).then(() => true, () => false);
      if (answer in cuenta) cuenta[answer]++;
      if (inside) cuenta.dentro++;
      else failed++;
      console.log(`${inside ? '✓' : '✗'} ${n}: Beto abierto, ${online ? 'conectado' : 'SIN conexión'} con Ana, tardó como mucho ${slow} ms en contestar; ${notes.join('; ') || 'sin respuesta'}; la ven dentro: ${Object.values(when).join(', ') || 'nadie'}`);
      if (!inside) break;
    }
    console.log(`Resumen: ${cuenta.entra} entran a la primera, ${cuenta.pendiente} quedan pendientes, ${cuenta.dentro} acaban dentro para los tres`);
  } catch (e) {
    failed++;
    console.error(`✗ ${e.message}`);
  } finally {
    await chrome?.close();
    server.closeAllConnections();
    server.close();
  }
  console.log(failed ? 'HAY PROBLEMAS.' : 'Todo bien.');
  process.exit(failed ? 1 : 0);
}
export { E as EVA };
