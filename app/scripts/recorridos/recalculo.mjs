// La primera apertura de un perfil grande con órdenes de salida, hecho con la
// versión de main: cuánto tarda, y que no cambie nada aunque se cierre a medias.
// aparte: tarda, y solo hace falta cuando cambia el cálculo de quién está
// partes: seguido cortes-1 cortes-2 cortes-3
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';

const [rama, base] = process.argv.slice(2).map((p) => resolve(p));
const { PARTE = 'seguido' } = process.env;
const MENSAJES = 35_000;
const VETOS = 60;

await recorrido(async ({ a, version }) => {
  const url = `http://lleno.localhost:${a.port}`;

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

  /** Todos los mensajes, los miembros y los vetos de cada servidor. */
  const leer = () => a.run(`(async () => {
    const salida = {};
    for (const s of (await order('servers')).sort((x, y) => x.name.localeCompare(y.name))) {
      const at = { chat: s.id, channel: (await order('channels', { server: s.id }))[0].id };
      const out = new Map();
      for (let before; ; ) {
        const page = await order('messages', { ...at, before, limit: 200 });
        const fresh = page.filter((m) => !out.has(m.id));
        if (!fresh.length) break;
        for (const m of fresh) out.set(m.id, JSON.stringify([m.id, m.ts, m.text]));
        before = Math.min(...fresh.map((m) => m.ts));
      }
      const sum = await crypto.subtle.digest('SHA-256', new TextEncoder().encode([...out.values()].sort().join('\\n')));
      salida[s.name] = {
        mensajes: out.size,
        huella: [...new Uint8Array(sum)].map((b) => b.toString(16).padStart(2, '0')).join('').slice(0, 16),
        miembros: (await order('members', { server: s.id })).length,
        vetos: (await order('bans', { server: s.id })).length,
      };
    }
    return JSON.stringify(salida);
  })()`);

  /** Abre la app y dice cuánto tardó en verse, en milisegundos. */
  const abre = async () => {
    await a.go(`${url}/`);
    return until('que se abra la app', () => a.run('window.__abierta'), 240);
  };

  await motor('base', base);
  await a.run(`(async () => {
    await order('setName', { name: 'Lucía' });
    await order('createServer', { name: 'Montaña' });
    await order('createServer', { name: 'Tranquilo' });
    const id = async (name) => (await order('servers')).find((s) => s.name === name).id;
    window.montana = await id('Montaña');
    window.tranquilo = await id('Tranquilo');
    window.where = { chat: montana, channel: (await order('channels', { server: montana }))[0].id };
    window.otro = { chat: tranquilo, channel: (await order('channels', { server: tranquilo }))[0].id };
    for (let i = 0; i < 200; i++) await order('sendMessage', { ...otro, text: 'Tranquilo ' + i });
  })()`);
  for (let from = 0; from < MENSAJES; from += 250) {
    await a.run(`(async () => {
      for (let i = ${from}; i < ${from + 250}; i++) await order('sendMessage', { ...where, text: 'Mensaje ' + i });
    })()`);
  }
  // Personas inventadas, vetadas, con el veto levantado y vetadas otra vez.
  await a.run(`(async () => {
    for (let i = 1; i <= ${VETOS}; i++) {
      const id = i.toString(16).padStart(64, '0');
      await order('banMember', { server: montana, id });
      await order('unbanMember', { server: montana, id });
      await order('banMember', { server: montana, id });
    }
  })()`);
  const antes = await leer();
  console.log('  con main:', antes);
  const { Montaña } = JSON.parse(antes);
  ok(Montaña.mensajes === MENSAJES && Montaña.vetos === VETOS, 'el perfil está lleno');
  await sleep(1500);

  await a.raton(1440, 900);
  await a.send('Page.addScriptToEvaluateOnNewDocument', {
    source: `setInterval(() => { if (!window.__abierta && document.querySelector('.shell')) window.__abierta = Math.round(performance.now()); }, 20)`,
  });
  const main = [];
  for (let k = 0; k < 4; k++) main.push(await abre());

  version('rama');
  if (PARTE !== 'seguido') {
    // Un ordenador lento, para que dé tiempo a cortar a medias.
    const carga = Array.from({ length: 8 }, () => spawn(process.execPath, ['-e', 'for(;;);'], { stdio: 'ignore' }));
    process.on('exit', () => carga.forEach((p) => p.kill('SIGKILL')));
    const desde = { 'cortes-1': 50, 'cortes-2': 85, 'cortes-3': 120 }[PARTE];
    const abiertas = [];
    for (let k = 0; k < 16; k++) {
      await a.send('Page.navigate', { url: `${url}/` });
      await sleep(desde + k * 100);
      abiertas.push(!!(await a.run('window.__abierta').catch(() => false)));
      // Hasta que no carga la vacía no se pide otra: Chrome se atasca.
      await a.go(`${url}/vacia`);
      await sleep(300);
    }
    carga.forEach((p) => p.kill('SIGKILL'));
    console.log('  cortes con la app ya abierta:', JSON.stringify(abiertas));
    ok(abiertas.includes(false), 'algún corte llega antes de que se abra');
  }
  const nueva = [];
  for (let k = 0; k < 4; k++) nueva.push(await abre());
  console.log('  TIEMPOS ' + JSON.stringify({ main, nueva }));
  await a.shot('abierta');

  await motor('rama', rama);
  const despues = await leer();
  ok(despues === antes, `no cambia nada: ${despues}`);
});
