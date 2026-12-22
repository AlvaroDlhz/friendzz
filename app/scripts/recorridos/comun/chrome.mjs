// Un Chrome sin ventana manejado por su puerto de depuración, sin dependencias.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

export async function until(what, test, seconds = 20) {
  const end = Date.now() + seconds * 1000;
  let last;
  while (Date.now() < end) {
    try {
      last = await test();
      if (last) return last;
    } catch (e) {
      last = e.message;
    }
    await sleep(120);
  }
  throw new Error(`no llegó a pasar: ${what} (${JSON.stringify(last)})`);
}

/** Arranca Chrome con un perfil vacío que se borra al salir, o con el de `dir` para volver a abrirlo. */
export async function launch(dir = mkdtempSync(join(tmpdir(), 'friendzz-recorrido-')), extra = []) {
  const path = [process.env.CHROME, '/usr/bin/google-chrome', '/usr/bin/chromium']
    .filter(Boolean)
    .find(existsSync);
  if (!path) throw new Error('no encuentro Chrome: di dónde está con la variable CHROME');
  // De una vez anterior quedaría el puerto viejo.
  rmSync(join(dir, 'DevToolsActivePort'), { force: true });
  const child = spawn(
    path,
    [
      '--headless=new',
      '--remote-debugging-port=0',
      `--user-data-dir=${dir}`,
      '--no-first-run',
      '--use-fake-device-for-media-stream',
      '--autoplay-policy=user-gesture-required',
      '--mute-audio',
      '--window-size=1440,900',
      '--disable-background-timer-throttling',
      '--disable-renderer-backgrounding',
      '--disable-backgrounding-occluded-windows',
      ...extra,
      'about:blank',
    ],
    { stdio: 'ignore' },
  );
  process.on('exit', () => {
    child.kill('SIGKILL');
    try {
      rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch {
      // Chrome puede tardar en soltar algún archivo: es una carpeta temporal.
    }
  });
  const file = join(dir, 'DevToolsActivePort');
  const [port, route] = await until(
    'que arranque Chrome',
    () => {
      const lines = existsSync(file) ? readFileSync(file, 'utf8').split('\n') : [];
      return lines.length > 1 && lines;
      // En una máquina recién encendida, el primer arranque puede pasar de 20 s.
    },
    60,
  );
  const ws = new WebSocket(`ws://127.0.0.1:${port}${route}`);
  await new Promise((ok, no) => ((ws.onopen = ok), (ws.onerror = no)));
  let next = 1;
  const waiting = new Map();
  const listeners = [];
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (!m.id) return listeners.forEach((f) => f(m));
    const [ok, no] = waiting.get(m.id);
    waiting.delete(m.id);
    m.error ? no(new Error(m.error.message)) : ok(m.result);
  };
  const send = (method, params = {}, sessionId) =>
    new Promise((ok, no) => {
      // Si Chrome no contesta, el recorrido tiene que decir dónde se quedó.
      const late = setTimeout(() => {
        const what = params.expression ?? params.url ?? '';
        no(new Error(`Chrome no contesta a ${method} ${String(what).slice(0, 200)}`));
      }, 60_000);
      const end = (f) => (value) => (clearTimeout(late), f(value));
      waiting.set(next, [end(ok), end(no)]);
      ws.send(JSON.stringify({ id: next++, method, params, sessionId }));
    });
  return { send, on: (f) => listeners.push(f), dir, child };
}

const KEYS = { Escape: 27, Enter: 13, Tab: 9, ArrowRight: 39, ArrowLeft: 37, ' ': 32 };

/** Abre una pestaña y la deja cargada. `before` se inyecta antes de la página. */
export async function openTab(chrome, url, out) {
  const { targetId } = await chrome.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await chrome.send('Target.attachToTarget', { targetId, flatten: true });
  const send = (method, params) => chrome.send(method, params, sessionId);
  // `errors` son fallos sin atrapar; `logs`, lo que la app escribe como error.
  const errors = [];
  const logs = [];
  chrome.on((m) => {
    if (m.sessionId !== sessionId) return;
    if (m.method === 'Runtime.exceptionThrown') {
      const d = m.params.exceptionDetails;
      errors.push(d.exception?.description ?? d.text);
    }
    if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error')
      logs.push(m.params.args.map((a) => a.value ?? a.description).join(' '));
  });
  await send('Runtime.enable');
  await send('Page.enable');
  const run = async (expression) => {
    const r = await send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    });
    if (r.exceptionDetails)
      throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  };
  const key = async (k, modifiers = 0) => {
    const b = { key: k, code: k === ' ' ? 'Space' : k, windowsVirtualKeyCode: KEYS[k], modifiers };
    const text = k === 'Enter' ? { text: '\r' } : k === ' ' ? { text: ' ' } : {};
    await send('Input.dispatchKeyEvent', { type: 'keyDown', ...b, ...text });
    await send('Input.dispatchKeyEvent', { type: 'keyUp', ...b });
  };
  const png = async () => {
    await send('Page.bringToFront');
    const late = sleep(15000).then(() => {
      throw new Error('la captura no llega');
    });
    const { data } = await Promise.race([send('Page.captureScreenshot', { format: 'png' }), late]);
    return Buffer.from(data, 'base64');
  };
  const shot = async (name) => {
    const data = await png();
    writeFileSync(join(out, `${name}.png`), data);
    return data;
  };
  const type = (text) => send('Input.insertText', { text });
  const close = () => chrome.send('Target.closeTarget', { targetId });
  await send('Page.navigate', { url });
  await until(
    `que cargue ${url}`,
    () => run('location.href!=="about:blank"&&document.readyState==="complete"'),
    40,
  );
  return { send, run, key, type, png, shot, close, errors, logs };
}
