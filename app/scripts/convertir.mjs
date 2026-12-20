// Prueba las conversiones de Word en un Chrome de verdad, sin ventana: leen
// archivos de desconocidos, y el XML, los dibujos y las letras los pone el
// navegador. Convierte los documentos de `ejemplos/`, comprueba el PDF que sale
// y que lo malo acaba en un error claro y rápido.
//
//     node scripts/convertir.mjs            prueba todo
//     node scripts/convertir.mjs --guardar  además deja los PDF en una carpeta
//
// Usa el Chrome instalado (o el de la variable CHROME) con un perfil vacío que
// se borra al acabar, y la política de seguridad de `vercel.json`.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32, deflateRawSync, inflateSync } from 'node:zlib';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { build } from 'vite';

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const work = mkdtempSync(join(tmpdir(), 'friendzz-convertir-'));
const keep = process.argv.includes('--guardar');

// ── Documentos ──────────────────────────────────────────────────────────

/** Un ZIP. `size` y `flags` dejan mentir sobre lo que lleva dentro. */
function zip(files, { size, flags = 0 } = {}) {
  const parts = [];
  const index = [];
  let at = 0;
  for (const [name, text] of Object.entries(files)) {
    const data = Buffer.from(text);
    const packed = deflateRawSync(data);
    const common = Buffer.alloc(26);
    common.writeUInt16LE(20, 0);
    common.writeUInt16LE(flags, 2);
    common.writeUInt16LE(8, 4);
    common.writeUInt32LE(crc32(data), 10);
    common.writeUInt32LE(packed.length, 14);
    common.writeUInt32LE(size ?? data.length, 18);
    common.writeUInt16LE(name.length, 22);
    const rest = Buffer.alloc(14);
    rest.writeUInt32LE(at, 10);
    parts.push(Buffer.from('PK\x03\x04'), common, Buffer.from(name), packed);
    index.push(Buffer.from('PK\x01\x02\x14\0'), common, rest, Buffer.from(name));
    at += 30 + name.length + packed.length;
  }
  const list = Buffer.concat(index);
  const end = Buffer.alloc(22);
  end.write('PK\x05\x06');
  end.writeUInt16LE(Object.keys(files).length, 8);
  end.writeUInt16LE(Object.keys(files).length, 10);
  end.writeUInt32LE(list.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...parts, list, end]);
}

const W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"';
const word = (body, options) =>
  zip({ 'word/document.xml': `<w:document ${W}><w:body>${body}</w:body></w:document>` }, options);
const paragraph = (text) => `<w:p><w:r><w:t>${text}</w:t></w:r></w:p>`;
const sample = (name) => readFileSync(join(app, 'ejemplos', name));

const informe = sample('informe.docx');
const blanks = `<a>${' '.repeat(80_000_000)}</a>`;
const ole = Buffer.concat([Buffer.from('d0cf11e0a1b11ae1', 'hex'), Buffer.alloc(2000)]);
let nested = paragraph('fondo');
for (let i = 0; i < 60; i++) nested = `<w:tbl><w:tr><w:tc>${nested}<w:p/></w:tc></w:tr></w:tbl>`;

const DAMAGED = 'El archivo está dañado o incompleto.';
const TOO_BIG = 'Lo que lleva dentro es demasiado grande.';
const OLD = 'Es un Word antiguo o tiene contraseña. Guárdalo como .docx sin contraseña.';

/**
 * Los que tienen que salir. `text` y `notes` son trozos que deben estar; `never`,
 * los que no pueden estar ni en el texto ni en los enlaces.
 */
const GOOD = [
  {
    name: 'informe.docx',
    pages: 2,
    text: ['1. Introducción', 'eñes, «comillas»', '1.250,40', '€', 'Frenos y cambios', '2.400,00 €', 'Página 1'],
    notes: [],
  },
  {
    name: 'tabla.docx',
    pages: 5,
    text: ['Primer punto', 'a)', 'Fila 1 ', 'Fila 60', 'Fin de la tabla', 'enlace malo', 'Página 5 de 5'],
    // El encabezado de la tabla se repite en cada página.
    times: ['Concepto', 5],
    links: ['https://example.org/a(b)?q=1&z=2'],
    notes: [],
  },
  {
    name: 'idiomas.docx',
    pages: 1,
    text: ['¿Qué tal, pingüino?', 'мягких французских', 'ψυχοφθόρα', 'Zażółć gęślą', '名前はまだ無い', '자유로우며', '👍🏽', 'negrita'],
    notes: ['emojis y alfabetos que nuestras letras no tienen'],
  },
  {
    name: 'especial.docx',
    pages: 5,
    text: ['TEXTO DEL CUADRO', 'Esta es la nota al pie', 'añadido', 'E=mc²', 'Fila alta', 'En dos columnas'],
    never: ['REPETIDO', 'BORRADO'],
    notes: [
      'No salen en el PDF: ',
      'gráficos',
      'imágenes enlazadas de internet',
      'Puede verse distinto: ',
      'notas al pie',
      'cuadros de texto',
      'cambios sin aceptar',
      'columnas',
    ],
  },
  { name: 'tablas-anidadas.docx', data: word(nested + paragraph('fin')), pages: 1, text: ['fin'], notes: [''] },
];

/** Los que tienen que fallar, y con qué mensaje. */
const BAD = [
  { name: 'cero.docx', data: Buffer.alloc(0), error: 'Ese archivo está vacío.' },
  { name: 'sin-texto.docx', data: word('<w:p/>'), error: 'El documento está vacío: no hay nada que poner en el PDF.' },
  { name: 'cortado.docx', data: informe.subarray(0, informe.length / 2), error: DAMAGED },
  { name: 'sin-documento.docx', data: zip({ 'otra.xml': '<a/>' }), error: DAMAGED },
  { name: 'xml-roto.docx', data: zip({ 'word/document.xml': '<w:document><w:body>' }), error: DAMAGED },
  { name: 'antiguo.doc', data: ole, error: OLD },
  { name: 'clave.docx', data: ole, error: OLD },
  { name: 'zip-con-clave.docx', data: word(paragraph('x'), { flags: 1 }), error: 'Tiene contraseña. Quítasela y vuelve a probar.' },
  { name: 'bomba.docx', data: zip({ 'word/document.xml': blanks }), error: TOO_BIG },
  { name: 'bomba-que-miente.docx', data: zip({ 'word/document.xml': blanks }, { size: 10 }), error: TOO_BIG },
  {
    name: 'entidades.docx',
    data: zip({
      'word/document.xml':
        `<!DOCTYPE a [<!ENTITY b "muchas veces"><!ENTITY c "&b;&b;&b;">]>` +
        `<w:document ${W}><w:body>${paragraph('&c;')}</w:body></w:document>`,
    }),
    error: DAMAGED,
  },
  {
    name: 'larguisimo.docx',
    data: word(paragraph('Una frase cualquiera que se repite. '.repeat(20)).repeat(2500)),
    error: 'Ocupa más de 200 páginas, que es lo que cabe. Divídelo en partes.',
  },
  {
    name: 'sin-conexion.docx',
    data: word(paragraph('hola')),
    offline: true,
    error: 'No se pudieron descargar las letras. Comprueba la conexión y vuelve a probar.',
  },
];
/** Lo que puede tardar un error en salir, en una máquina lenta. */
const SOON = 5000;

// ── Lo que corre en el navegador ────────────────────────────────────────

const ENTRY = `
import { i18n } from '/src/lib/i18n.svelte.ts';
import { detect } from '/src/lib/convert/formats.ts';
import { docxText } from '/src/lib/convert/docx.ts';
import { pdfText, pdfToImages } from '/src/lib/convert/pdf.ts';
import { wordToPdf } from '/src/lib/convert/wordpdf.ts';

i18n.set('es');
const blocked = [];
addEventListener('securitypolicyviolation', (e) => blocked.push(e.violatedDirective + ' ' + e.blockedURI));
const nothing = () => {};

/** Cuánta tinta lleva la primera página, de 0 a 1. */
async function ink(pdf, signal) {
  const [{ blob }] = await pdfToImages(pdf, 'png', 'low', '1', nothing, signal);
  const image = await createImageBitmap(blob);
  const canvas = new OffscreenCanvas(image.width, image.height);
  const ctx = canvas.getContext('2d');
  ctx.drawImage(image, 0, 0);
  const { data } = ctx.getImageData(0, 0, image.width, image.height);
  let dark = 0;
  for (let i = 0; i < data.length; i += 4) if (data[i] + data[i + 1] + data[i + 2] < 600) dark++;
  return (dark * 4) / data.length;
}

globalThis.convertir = async (name) => {
  const { signal } = new AbortController();
  const file = new File([await (await fetch('/doc/' + name)).blob()], name);
  // A TXT va por otro camino, con sus propios controles.
  const plain = await docxText(file).then((text) => ({ text }), (e) => ({ error: e.message }));
  const start = performance.now();
  try {
    if ((await detect(file)) !== 'docx') throw new Error('no lo reconoce como Word');
    const { blob, pages, notes } = await wordToPdf(file, name, nothing, nothing, signal);
    const ms = performance.now() - start;
    await fetch('/pdf/' + name, { method: 'POST', body: blob });
    return {
      ms, pages, notes, blocked, plain,
      text: await pdfText(blob, '', nothing, signal),
      ink: await ink(blob, signal),
    };
  } catch (e) {
    return { ms: performance.now() - start, error: e.message, stack: e.stack, blocked, plain };
  }
};

/** Cancelar a medias tiene que pararlo, no dejarlo acabar. */
globalThis.cancelar = async (name) => {
  const stop = new AbortController();
  const file = new File([await (await fetch('/doc/' + name)).blob()], name);
  return wordToPdf(file, name, () => stop.abort(), nothing, stop.signal).then(
    () => 'terminó',
    (e) => e.name,
  );
};
globalThis.listo = true;
`;

async function bundle() {
  const id = '/friendzz-prueba.js';
  await build({
    root: app,
    configFile: false,
    logLevel: 'error',
    publicDir: false,
    plugins: [
      {
        name: 'friendzz-prueba',
        enforce: 'pre',
        resolveId: (source) => (source === id ? id : undefined),
        load: (source) => (source === id ? ENTRY : undefined),
      },
      svelte({ configFile: false }),
    ],
    build: {
      target: 'es2022',
      minify: false,
      outDir: join(work, 'web'),
      rollupOptions: { input: id, output: { entryFileNames: 'prueba.js' } },
    },
  });
}

// ── Servirlo ────────────────────────────────────────────────────────────

const docs = new Map([...GOOD, ...BAD].map((d) => [d.name, d.data ?? sample(d.name)]));
const pdfs = new Map();
let offline = false;

const TYPES = { '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm' };
const headers = Object.fromEntries(
  JSON.parse(readFileSync(join(app, 'vercel.json'), 'utf8'))
    .headers.find((h) => h.source === '/(.*)')
    .headers.map((h) => [h.key, h.value]),
);

async function answer(req, res) {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname));
  const name = path.split('/').pop();
  if (path.startsWith('/pdf/')) {
    pdfs.set(name, Buffer.concat(await req.toArray()));
    return res.writeHead(204).end();
  }
  if (path === '/') {
    res.writeHead(200, { ...headers, 'Content-Type': 'text/html' });
    return res.end('<!doctype html><base href="/"><script type="module" src="/prueba.js"></script>');
  }
  const file = path.startsWith('/fonts/')
    ? !offline && join(app, 'public', path)
    : path.startsWith('/pdfjs/')
      ? join(app, 'node_modules/pdfjs-dist', path.slice('/pdfjs'.length))
      : join(work, 'web', path);
  const body = path.startsWith('/doc/') ? docs.get(name) : file && existsSync(file) ? readFileSync(file) : undefined;
  if (!body) return res.writeHead(404).end();
  res.writeHead(200, { ...headers, 'Content-Type': TYPES[extname(path)] ?? 'application/octet-stream' });
  res.end(body);
}

// ── Chrome ──────────────────────────────────────────────────────────────

function findChrome() {
  const places = [
    process.env.CHROME,
    ...['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser', 'microsoft-edge'].flatMap((name) =>
      (process.env.PATH ?? '').split(':').map((dir) => join(dir, name)),
    ),
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ];
  const found = places.find((path) => path && existsSync(path));
  if (!found) throw new Error('No encuentro Chrome. Dime dónde está con la variable CHROME.');
  return found;
}

/** Habla con Chrome por un tubo: sin puertos abiertos ni bibliotecas. */
function launch(origin) {
  const child = spawn(
    findChrome(),
    [
      '--headless=new',
      '--remote-debugging-pipe',
      `--user-data-dir=${join(work, 'perfil')}`,
      '--no-first-run',
      '--disable-extensions',
      '--disable-background-networking',
      '--disable-component-update',
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] },
  );
  const waiting = new Map();
  const outside = [];
  let last = 0;
  let pending = '';
  const gone = new Promise((_, fail) => {
    child.once('error', fail);
    child.once('exit', () => fail(new Error('Chrome se ha cerrado.')));
  });
  gone.catch(() => {});
  child.stdio[3].on('error', () => {});
  child.stdio[4].setEncoding('utf8').on('data', (chunk) => {
    const messages = (pending + chunk).split('\0');
    pending = messages.pop();
    for (const message of messages.map((m) => JSON.parse(m))) {
      if (message.method === 'Network.requestWillBeSent') {
        const { url } = message.params.request;
        if (!url.startsWith(origin) && !/^(blob|data):/.test(url)) outside.push(url);
      }
      const done = waiting.get(message.id);
      waiting.delete(message.id);
      if (message.error) done?.fail(new Error(message.error.message));
      else done?.ok(message.result);
    }
  });
  const send = (method, params = {}, sessionId) => {
    const id = ++last;
    let timer;
    const reply = new Promise((ok, fail) => {
      waiting.set(id, { ok, fail });
      timer = setTimeout(() => fail(new Error(`${method} no responde`)), 60_000);
      child.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
    });
    return Promise.race([reply, gone]).finally(() => clearTimeout(timer));
  };
  return { child, send, outside };
}

// ── Comprobar ───────────────────────────────────────────────────────────

/** Mira el PDF por dentro, sin la indulgencia de los lectores. */
function inspect(pdf) {
  const wrong = [];
  const raw = pdf.toString('latin1');
  if (!raw.startsWith('%PDF-') || !raw.endsWith('%%EOF\n')) wrong.push('no empieza o no acaba como un PDF');
  const at = Number(/startxref\n(\d+)\n%%EOF\n$/.exec(raw)?.[1]);
  const table = /^xref\n0 (\d+)\n/.exec(raw.slice(at));
  if (!table) return { wrong: [...wrong, 'el índice no está donde dice'], links: [], pages: 0 };
  const rows = raw.slice(at + table[0].length).split('\n', Number(table[1]));
  for (const [id, row] of rows.entries()) {
    if (id === 0) continue;
    const from = Number(row.slice(0, 10));
    if (!raw.startsWith(`${id} 0 obj\n`, from)) wrong.push(`el objeto ${id} no está en su sitio`);
    const head = /<< (.*?) \/Length (\d+) >>\nstream\n/sy;
    head.lastIndex = from + `${id} 0 obj\n`.length;
    const stream = head.exec(raw);
    if (!stream) continue;
    const end = head.lastIndex + Number(stream[2]);
    if (!raw.startsWith('\nendstream\nendobj\n', end)) wrong.push(`el objeto ${id} no mide lo que dice`);
    if (/\/Filter \/FlateDecode/.test(stream[1])) {
      try {
        inflateSync(pdf.subarray(head.lastIndex, end));
      } catch {
        wrong.push(`el objeto ${id} no se descomprime`);
      }
    }
  }
  for (const [, id] of raw.matchAll(/(?<=[ [])(\d+) 0 R\b/g)) {
    if (Number(id) >= rows.length) wrong.push(`apunta al objeto ${id}, que no existe`);
  }
  return {
    wrong,
    pages: Number(/\/Type \/Pages \/Count (\d+)/.exec(raw)?.[1]),
    // Un enlace de varias palabras son varios recuadros con la misma dirección.
    links: [
      ...new Set([...raw.matchAll(/\/URI \(((?:\\.|[^\\)])*)\)/g)].map((m) => m[1].replace(/\\(.)/g, '$1'))),
    ],
  };
}

const flat = (text) => text.replace(/\s+/g, ' ');

function checkGood(doc, got, pdf) {
  if (got.error !== undefined) return [`falla: ${got.error}`, got.stack];
  const wrong = [];
  const { links, ...inside } = inspect(pdf);
  wrong.push(...inside.wrong);
  if (got.pages !== doc.pages) wrong.push(`tiene ${got.pages} páginas y esperaba ${doc.pages}`);
  if (inside.pages !== got.pages) wrong.push(`dice ${got.pages} páginas y el PDF lleva ${inside.pages}`);
  const text = flat(got.text);
  for (const part of doc.text) if (!text.includes(part)) wrong.push(`falta el texto «${part}»`);
  for (const part of doc.never ?? []) if (text.includes(part)) wrong.push(`sobra el texto «${part}»`);
  if (doc.times) {
    const [part, times] = doc.times;
    const found = text.split(part).length - 1;
    if (found !== times) wrong.push(`«${part}» sale ${found} veces y esperaba ${times}`);
  }
  if (links.join() !== (doc.links ?? []).join()) wrong.push(`enlaces: ${links.join(', ') || 'ninguno'}`);
  const notes = got.notes.join(' ');
  for (const part of doc.notes) if (!notes.includes(part)) wrong.push(`falta el aviso «${part}»`);
  if (doc.notes.length === 0 && notes) wrong.push(`avisa sin motivo: ${notes}`);
  if (got.ink < 0.0001) wrong.push('la primera página sale en blanco');
  if (!got.plain.text?.trim()) wrong.push('pasado a TXT sale vacío');
  return wrong;
}

function checkBad(doc, got) {
  if (got.error === undefined) return [`no falla: da ${got.pages} páginas`];
  const wrong = [];
  if (got.error !== doc.error) wrong.push(`dice «${got.error}» y esperaba «${doc.error}»`);
  if ([DAMAGED, TOO_BIG].includes(doc.error) && got.plain.error !== doc.error) {
    wrong.push(`pasado a TXT ${got.plain.error ? `dice «${got.plain.error}»` : 'no falla'}`);
  }
  if (got.ms > SOON) wrong.push(`tarda ${Math.round(got.ms)} ms en fallar`);
  return wrong;
}

let failures = 0;
function report(name, wrong, detail = '') {
  if (wrong.length > 0) failures++;
  console.log(`${wrong.length > 0 ? '✗' : '✓'} ${name}${detail && ` · ${detail}`}`);
  for (const line of wrong.slice(0, 8)) console.log(`    ${line}`);
  if (wrong.length > 8) console.log(`    … y ${wrong.length - 8} más`);
}

const server = createServer((req, res) => {
  answer(req, res).catch(() => res.destroy());
});
let chrome;
try {
  await bundle();
  await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
  const origin = `http://127.0.0.1:${server.address().port}`;
  chrome = launch(origin);
  const { targetId } = await chrome.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await chrome.send('Target.attachToTarget', { targetId, flatten: true });
  await chrome.send('Network.enable', {}, sessionId);

  const run = async (expression) => {
    const reply = await chrome.send(
      'Runtime.evaluate',
      { expression, awaitPromise: true, returnByValue: true },
      sessionId,
    );
    if (reply.exceptionDetails) throw new Error(reply.exceptionDetails.exception?.description ?? 'fallo en la página');
    return reply.result.value;
  };
  /** Cada vez desde cero, para que nada quede guardado de la anterior. */
  const open = async () => {
    await chrome.send('Page.navigate', { url: origin }, sessionId);
    for (let i = 0; i < 200; i++) {
      if (await run('globalThis.listo === true').catch(() => false)) return;
      await new Promise((ok) => setTimeout(ok, 50));
    }
    throw new Error('La página de prueba no arranca.');
  };

  await open();
  const blocked = new Set();
  for (const doc of GOOD) {
    const got = await run(`convertir(${JSON.stringify(doc.name)})`);
    got.blocked.forEach((b) => blocked.add(b));
    const pdf = pdfs.get(doc.name);
    const detail = pdf && `${got.pages} p., ${Math.round(pdf.length / 1024)} KB, ${Math.round(got.ms)} ms`;
    report(doc.name, checkGood(doc, got, pdf), detail);
  }
  for (const doc of BAD) {
    if (doc.offline) {
      offline = true;
      await chrome.send('Network.setCacheDisabled', { cacheDisabled: true }, sessionId);
      await open();
    }
    const got = await run(`convertir(${JSON.stringify(doc.name)})`);
    got.blocked.forEach((b) => blocked.add(b));
    report(doc.name, checkBad(doc, got), `${Math.round(got.ms)} ms`);
    offline = false;
  }
  const stopped = await run(`cancelar('tabla.docx')`);
  report('cancelar a medias', stopped === 'AbortError' ? [] : [`acaba en «${stopped}»`]);
  report('nada pedido fuera', [...new Set(chrome.outside)]);
  report('política de seguridad', [...blocked]);
  if (keep) {
    const dir = mkdtempSync(join(tmpdir(), 'friendzz-pdf-'));
    for (const [name, pdf] of pdfs) writeFileSync(join(dir, name.replace(/\.docx$/, '.pdf')), pdf);
    console.log(`Los PDF están en ${dir}`);
  }
} catch (e) {
  failures++;
  console.error(e);
} finally {
  if (chrome && chrome.child.exitCode === null && chrome.child.pid) {
    const closed = new Promise((ok) => chrome.child.once('exit', ok));
    const force = setTimeout(() => chrome.child.kill('SIGKILL'), 3000);
    chrome.send('Browser.close').catch(() => {});
    await closed;
    clearTimeout(force);
  }
  server.closeAllConnections();
  server.close();
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
console.log(failures === 0 ? 'Conversiones: todo bien.' : `Conversiones: ${failures} con fallos.`);
process.exitCode = failures === 0 ? 0 : 1;
