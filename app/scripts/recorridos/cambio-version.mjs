// Muchos perfiles hechos con la versión publicada antes, abiertos con la nueva
// tras un rato abiertos: si alguno no abre, dice qué enseña la pantalla.
// partes: sin-espera-1 sin-espera-2 lento-1 lento-2 espera-1 espera-2
import { createServer } from 'node:http';
import { existsSync, mkdirSync, readFileSync, statSync } from 'node:fs';
import { extname, join, normalize, resolve } from 'node:path';
import { launch, openTab, sleep, until } from './comun/chrome.mjs';

const [NUEVA, BASE, SALIDA] = process.argv.slice(2).map((p) => resolve(p));
mkdirSync(SALIDA, { recursive: true });
const parte = process.env.PARTE ?? 'sin-espera-1';
const espera = parte.startsWith('espera') ? 250_000 : 0;
const lento = parte.startsWith('lento') ? 4 : 1;
const veces = espera ? 2 : lento > 1 ? 8 : 16;
const headers = JSON.parse(readFileSync(new URL('../../vercel.json', import.meta.url), 'utf8')).headers;
const T = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.svg': 'image/svg+xml', '.json': 'application/json', '.webp': 'image/webp', '.woff2': 'font/woff2' };
let raiz = BASE;
createServer((q, s) => {
  const path = new URL(q.url, 'http://x').pathname;
  let f = join(raiz, normalize(path));
  if (existsSync(f) && statSync(f).isDirectory()) f = join(f, 'index.html');
  if (!existsSync(f)) return s.writeHead(404).end();
  for (const h of headers) if (new RegExp(`^${h.source}$`).test(path)) for (const k of h.headers) s.setHeader(k.key, k.value);
  s.setHeader('content-type', T[extname(f)] ?? 'application/octet-stream');
  s.end(readFileSync(f));
}).listen(5391, '127.0.0.1');

const una = async (i) => {
  const U = `http://p${i}.localhost:5391/`;
  raiz = BASE;
  const c = await launch();
  const a = await openTab(c, U, SALIDA);
  await a.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  await a.send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
  await a.send('Page.addScriptToEvaluateOnNewDocument', { source: `try{localStorage.setItem('friendzz.idioma','es')}catch{}` });
  if (lento > 1) await a.send('Emulation.setCPUThrottlingRate', { rate: lento });
  const abre = async (sel, que) => {
    const t = Date.now();
    try {
      await until(que, () => a.run(`(()=>{if(document.querySelector('${sel}'))return true;[...document.querySelectorAll('nav button')].find(b=>/Abrir friendzz/.test(b.innerText))?.click();return false})()`).catch(() => false), 60);
      return Date.now() - t;
    } catch (e) {
      console.log('  MAL', i, que, '|', await a.run(`document.body.innerText.replace(/\\s+/g,' ').slice(0,400)`).catch(() => 'no responde'), JSON.stringify([a.errors, a.logs]).slice(0, 600));
      await a.shot(`no-abre-${i}-${que}`).catch(() => {});
      throw e;
    }
  };
  const pulsa = (re) => a.run(`[...document.querySelectorAll('button')].find(b=>${re}.test(b.innerText+b.title)&&b.offsetWidth)?.click()`);
  try {
    await a.send('Page.navigate', { url: U });
    await sleep(1500);
    await abre('#name', 'alta-anterior');
    await sleep(400);
    await a.run(`document.querySelector('#name').focus()`);
    await a.type(`Perfil ${i}`);
    await a.key('Enter');
    await abre('.shell', 'entra-anterior');
    await sleep(1500);
    await pulsa('/Añadir servidor/');
    await until('ventana', () => a.run(`!!document.querySelector('dialog[open] input')`), 20);
    await sleep(300);
    await a.type('Guardado');
    await a.key('Enter');
    await until('chat', () => a.run(`!!document.querySelector('.composer textarea')`), 20);
    await a.run(`document.querySelector('.composer textarea').focus()`);
    await a.type('mensaje de antes');
    await a.key('Enter');
    await sleep(1500 + espera);
    const ms = [];
    for (const [que, dir] of [['nueva-1', NUEVA], ['nueva-2', NUEVA], ['anterior', BASE], ['nueva-3', NUEVA]]) {
      raiz = dir;
      await a.send('Page.navigate', { url: U });
      await sleep(300);
      ms.push(await abre('.shell', que));
      await sleep(800);
      await pulsa('/Guardado/');
      await until('el mensaje', () => a.run(`/mensaje de antes/.test(document.querySelector('.shell').innerText)`), 20);
    }
    console.log('  bien', i, parte, ms.join(' '));
    return true;
  } catch (e) {
    console.log('  MAL', i, e.message);
    return false;
  } finally {
    await c.send('Browser.close').catch(() => {});
  }
};
let mal = 0;
const fin = Date.now() + 14 * 60_000;
let n = 0;
while (n < veces && Date.now() < fin) if (!(await una(++n))) mal++;
console.log(mal ? `${mal} de ${n} mal` : `todo bien, ${n}`);
process.exit(mal ? 1 : 0);
