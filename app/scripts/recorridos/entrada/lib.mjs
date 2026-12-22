// Servidor con las cabeceras de Vercel + Chrome real de prueba, con perfil propio.
import { spawn } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync, readdirSync, rmSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join, normalize } from 'node:path';
/** Carpeta temporal, con el perfil del navegador; las capturas van a la de salida. */
export const S = process.env.TRABAJO;
const OUT = process.env.SALIDA;
/** La web que se prueba, ya compilada. */
export const DIST = process.env.DIST;
/** Sin tarjeta gráfica (GitHub) dibuja por programa. */
export const GPU = (process.env.GPU ?? '--enable-unsafe-swiftshader --use-angle=swiftshader --ignore-gpu-blocklist').split(' ').filter(Boolean);
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export async function until(what, test, s = 40, every = 100) {
  const end = Date.now() + s * 1000;
  while (Date.now() < end) { const v = await test(); if (v) return v; await sleep(every); }
  throw new Error('no llegó a pasar: ' + what);
}
const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json', '.png': 'image/png', '.svg': 'image/svg+xml', '.webmanifest': 'application/manifest+json' };
const headers = JSON.parse(readFileSync(new URL('../../../vercel.json', import.meta.url), 'utf8')).headers.find((h) => h.source === '/(.*)').headers;
export async function serve(port, dist) {
  const box = { dist };
  const srv = createServer((q, r) => {
    const path = decodeURIComponent(new URL(q.url, 'http://x').pathname);
    for (const h of headers) r.setHeader(h.key, h.value);
    r.setHeader('Cache-Control', 'no-store');
    if (path === '/vacia') { r.setHeader('Content-Type', TYPES['.html']); return r.end('<!doctype html><title>prueba</title>'); }
    const f = join(box.dist, normalize(path === '/' ? '/index.html' : path));
    if (!f.startsWith(box.dist) || !existsSync(f)) return r.writeHead(404).end();
    r.setHeader('Content-Type', TYPES[extname(f)] ?? 'application/octet-stream'); const body = readFileSync(f); if (box.slow && /\/(es-[^/]*\.js|licenses[^/]*\.json)$/.test(path)) setTimeout(() => r.end(body), box.slow); else r.end(body);
  });
  await new Promise((ok, no) => srv.once('error', no).listen(port, '127.0.0.1', ok));
  box.close = () => { srv.closeAllConnections(); srv.close(); };
  return box;
}
export async function launch(dir, extra = []) {
  rmSync(join(dir, 'DevToolsActivePort'), { force: true });
  const child = spawn(process.env.CHROME ?? 'google-chrome', [...(process.env.CI ? ['--no-sandbox'] : []), '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${dir}`, '--no-first-run', '--window-size=1440,900', '--disable-extensions', '--lang=es-ES', '--accept-lang=es-ES', ...extra, 'about:blank'], { stdio: 'ignore', env: { ...process.env, LANGUAGE: 'es' } });
  process.on('exit', () => child.kill()); for (const s of ['SIGTERM', 'SIGINT']) process.on(s, () => process.exit(1));
  const pf = join(dir, 'DevToolsActivePort');
  const [port, route] = await until('que arranque Chrome', () => { const l = existsSync(pf) ? readFileSync(pf, 'utf8').split('\n') : []; return l.length > 1 && l; });
  const ws = new WebSocket(`ws://127.0.0.1:${port}${route}`);
  await new Promise((ok, no) => ((ws.onopen = ok), (ws.onerror = no)));
  let next = 1; const waiting = new Map(); const on = new Set();
  ws.onmessage = ({ data }) => { const m = JSON.parse(data);
    if (m.id) { const [ok, no] = waiting.get(m.id) ?? []; waiting.delete(m.id); return m.error ? no?.(new Error(m.error.message)) : ok?.(m.result); }
    for (const f of on) f(m); };
  const send = (method, params = {}, sessionId) => new Promise((ok, no) => { waiting.set(next, [ok, no]); ws.send(JSON.stringify({ id: next++, method, params, sessionId })); });
  return { send, on, close: async () => { const gone = new Promise((ok) => child.once('exit', ok)); await send('Browser.close').catch(() => child.kill()); await gone; } };
}
export async function open(chrome, url, { w = 1440, h = 900, dpr = 1, before = '', reduced = false, tactil = false } = {}) {
  const { targetId } = await chrome.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await chrome.send('Target.attachToTarget', { targetId, flatten: true });
  const send = (m, p) => chrome.send(m, p, sessionId);
  const errors = [], frames = [];
  const listen = (m) => { if (m.sessionId !== sessionId) return;
    if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
    if (m.method === 'Runtime.consoleAPICalled' && ['error', 'warning'].includes(m.params.type)) errors.push(m.params.args.map((a) => a.value ?? a.description).join(' '));
    if (m.method === 'Log.entryAdded' && m.params.entry.level === 'error') errors.push(m.params.entry.text);
    if (m.method === 'Page.screencastFrame') { frames.push({ t: m.params.metadata.timestamp, data: m.params.data }); void send('Page.screencastFrameAck', { sessionId: m.params.sessionId }); } };
  chrome.on.add(listen);
  await Promise.all([send('Runtime.enable'), send('Page.enable'), send('Log.enable')]);
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: dpr, mobile: tactil, ...(tactil && { screenWidth: w, screenHeight: h }) });
  if (tactil) await send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
  if (reduced) await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
  if (before) await send('Page.addScriptToEvaluateOnNewDocument', { source: before });
  await send('Page.navigate', { url });
  const run = async (expression) => { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r.result.value; };
  await until('que cargue ' + url, () => run('location.href !== "about:blank" && document.readyState === "complete"').catch(() => false));
  return { send, run, errors, frames, async shot(name) { const r = await send('Page.captureScreenshot', { format: 'png' }); writeFileSync(`${OUT}/${name}.png`, Buffer.from(r.data, 'base64')); },
    close: () => { chrome.on.delete(listen); return chrome.send('Target.closeTarget', { targetId }); } };
}
/** El nodo de una persona sin interfaz. */
export async function person(chrome, base, dist, network = 'local') {
  const worker = readdirSync(join(dist, 'assets')).find((f) => /^worker-.*\.js$/.test(f));
  const page = await open(chrome, `${base}/vacia`);
  await page.run(`new Promise((ok, no) => { const w = new Worker('/assets/${worker}', { type: 'module', name: '${network}' }); const waiting = new Map(); let next = 1;
    window.order = (cmd, args) => new Promise((ok, no) => { waiting.set(next, [ok, no]); w.postMessage({ kind: 'call', id: next++, cmd, args }); });
    w.onerror = (e) => no(new Error(e.message || 'el worker no arrancó'));
    w.onmessage = ({ data }) => { if (data.kind === 'ready') ok(); if (data.kind === 'failed') no(new Error(data.error));
      if (data.kind === 'result') { const [ok, no] = waiting.get(data.id); waiting.delete(data.id); data.ok ? ok(data.value) : no(new Error(data.error)); } }; })`);
  const call = async (cmd, args = {}) => { try { return JSON.parse(await page.run(`order(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`)); } catch (e) { throw new Error(`${cmd}: ${e.message}`); } };
  return { call, run: page.run, close: page.close };
}
