// La espera del arranque cuando no hay datos que convertir: primero solo la
// ruedita, luego que se está preparando y, si es la primera vez, que tarda más.
// necesita: app/src/components/Updating.svelte
import { execSync, spawn } from 'node:child_process';
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';

const PREPARANDO = 'Preparando friendzz…';
const PRIMERA = 'La primera vez tarda un poco más.';

// Entrega los mensajes del motor cuando se le dice, y apunta en cada imagen qué se ve.
const WATCH = `(() => {
  const espera = +(localStorage.getItem('espera') ?? 0);
  const Real = window.Worker;
  const visto = (window.__visto = []);
  const leido = (window.__leido = []);
  let t0 = null;
  const mira = () => {
    const status = document.querySelector('main [role=status][aria-atomic]');
    const rueda = status?.parentElement.querySelector('.spinner');
    visto.push({
      ms: Math.round(performance.now() - t0),
      sale: !!status,
      y: rueda ? Math.round(rueda.getBoundingClientRect().y + rueda.getBoundingClientRect().height / 2) : null,
      textos: status ? [...status.children].map((e) => [e.innerText, +getComputedStyle(e).opacity]) : [],
    });
    requestAnimationFrame(mira);
  };
  new MutationObserver((list) => {
    for (const m of list) for (const n of m.addedNodes)
      if (n.nodeType === 1 && m.target.closest?.('[role=status][aria-atomic]')) leido.push(n.innerText);
  }).observe(document, { childList: true, subtree: true });
  window.Worker = class extends Real {
    constructor(...args) {
      super(...args);
      if (t0 === null) { t0 = performance.now(); window.__t0 = t0; mira(); }
    }
    set onmessage(handler) {
      super.onmessage = (e) => {
        const falta = t0 + espera - performance.now();
        if (falta > 0) setTimeout(() => handler(e), falta);
        else handler(e);
      };
    }
  };
})()`;

await recorrido(async ({ a }) => {
  await a.send('Page.addScriptToEvaluateOnNewDocument', { source: WATCH });
  const sitio = (host) => `http://${host}.localhost:${a.port}`;
  /** Abre y, si sale la portada, entra. */
  const abre = async (host, espera) => {
    await a.go(`${sitio(host)}/vacia`);
    await a.run(`localStorage.setItem('espera', '${espera}')`);
    await a.go(`${sitio(host)}/`);
    await until('que arranque el motor', () =>
      a.run(`(() => {
        if (window.__t0) return true;
        [...document.querySelectorAll('nav button')].find((b) => /Abrir friendzz/.test(b.innerText))?.click();
        return false;
      })()`), 30);
  };
  const van = () => a.run('performance.now() - window.__t0');
  const hasta = async (ms) => sleep(Math.max(0, ms - (await van())));
  const lista = () => until('que abra', () => a.run(`window.__visto.some((v) => v.sale) && !window.__visto.at(-1).sale`), 90);
  const resumen = async () => {
    const visto = await a.run('window.__visto');
    const desde = (texto) => visto.find((v) => v.textos.some(([t]) => t === texto))?.ms ?? null;
    const sale = visto.filter((v) => v.sale);
    return {
      abre: visto.find((v, i) => i && !v.sale && visto[i - 1].sale)?.ms ?? null,
      preparando: desde(PREPARANDO),
      primera: desde(PRIMERA),
      opaco: Math.max(0, ...sale.flatMap((v) => v.textos.map(([, o]) => o))),
      alturas: [...new Set(sale.map((v) => v.y).filter((y) => y !== null))],
      leido: await a.run('window.__leido'),
    };
  };

  // Un navegador nuevo y un arranque de 12 segundos.
  await abre('nuevo', 12_000);
  await hasta(1000);
  await a.shot('arranque-1-ruedita');
  await hasta(3300);
  await a.shot('arranque-2-preparando');
  await hasta(6300);
  await a.shot('arranque-3-primera-vez');
  let r = await resumen();
  console.log('  nuevo, lento:', JSON.stringify(r));
  ok(r.preparando >= 1950 && r.preparando < 2600 || r.preparando, 'a los 2 s dice que se prepara, no antes');
  ok(r.primera >= 4950 && r.primera < 5600 || r.primera, 'a los 5 s, que la primera vez tarda más');
  ok(r.alturas.length === 1 || r.alturas, 'la ruedita no se mueve al salir los textos');
  ok(r.leido.join('|') === `${PREPARANDO}|${PRIMERA}` || r.leido, 'el lector de pantalla recibe cada texto una vez');
  for (const width of [1024, 1280, 1440, 1920]) {
    await a.raton(width, width === 1024 ? 768 : 900);
    ok(
      await a.run(`(() => {
        const all = [...document.querySelectorAll('main [role=status] p')];
        if (all.length !== 2) return 'ya no está';
        return document.documentElement.scrollWidth <= innerWidth && all.every((e) => {
          const r = e.getBoundingClientRect();
          return r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight;
        });
      })()`),
      `cabe a ${width}`,
    );
  }
  await a.raton(1440, 900);
  await lista();

  // Donde ya se había abierto, no es la primera vez.
  await abre('nuevo', 7000);
  await lista();
  r = await resumen();
  console.log('  conocido, lento:', JSON.stringify(r));
  ok(r.preparando !== null && r.primera === null, 'donde ya se abrió no dice que sea la primera vez');

  // Si abre justo cuando iba a salir el texto, no parpadea.
  for (const menos of [false, true]) {
    await a.send('Emulation.setEmulatedMedia', {
      features: [{ name: 'prefers-reduced-motion', value: menos ? 'reduce' : 'no-preference' }],
    });
    for (const ms of [1500, 1950, 2000, 2050, 2100]) {
      await abre('nuevo', ms);
      await lista();
      r = await resumen();
      console.log(`  abre a los ${ms}${menos ? ', menos movimiento' : ''}:`, JSON.stringify(r));
      ok(r.opaco <= 0.35 || r, `abre a los ${ms} ms${menos ? ' con menos movimiento' : ''}: no parpadea`);
      ok(r.alturas.length === 1 || r.alturas, '  y la ruedita no salta');
    }
  }
  await a.send('Emulation.setEmulatedMedia', { features: [] });

  // En tableta y teléfono, si a los 20 s no ha avanzado nada, se pide una captura y se dice en qué aparato.
  const agente = await a.run('navigator.userAgent');
  for (const [que, w, h, movil, n] of [['tableta', 1180, 820, '', 4], ['teléfono', 360, 640, 'Mobile ', 6]]) {
    await a.send('Emulation.setUserAgentOverride', {
      userAgent: `Mozilla/5.0 (Linux; Android 15; Pixel) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 ${movil}Safari/537.36`,
    });
    await a.size(w, h);
    await abre('nuevo', 24_000);
    await hasta(3300);
    ok((await a.run('window.__leido')).join() === PREPARANDO, `${que}: a los 2 s dice que se prepara`);
    await a.shot(`arranque-${n}-${movil ? 'telefono' : 'tableta'}-preparando`);
    await hasta(19_000);
    ok(!(await a.run('window.__leido')).some((x) => /Está tardando/.test(x)), `${que}: antes de 20 s no avisa de que tarda`);
    await hasta(21_500);
    const aviso = await a.run(`[...document.querySelectorAll('main [role=status] p')].map((e) => e.innerText)`);
    ok((aviso.length === 3 && /^Está tardando más/.test(aviso[0]) && aviso[2].length > 5) || aviso, `${que}: a los 20 s deja reintentar, pide una captura y dice el aparato`);
    ok(
      await a.run(`document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll('main [role=status] p')].every((e) => {
        const r = e.getBoundingClientRect();
        return r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight;
      })`),
      `${que}: y cabe`,
    );
    await a.shot(`arranque-${n + 1}-${movil ? 'telefono' : 'tableta'}-tarda`);
    await lista();
  }
  await a.send('Emulation.setUserAgentOverride', { userAgent: agente });
  await a.raton(1440, 900);

  // De verdad: un navegador nuevo en un ordenador muy cargado, sin esperas puestas.
  const carga = Array.from({ length: 16 }, () => spawn(process.execPath, ['-e', 'for(;;);'], { stdio: 'ignore' }));
  process.on('exit', () => carga.forEach((p) => p.kill('SIGKILL')));
  // Chrome, además, con menos turno que ellos.
  execSync('pgrep -f remote-debugging-port | xargs renice -n 10 -p; pgrep -f type=zygote | xargs renice -n 10 -p; pgrep -f type=renderer | xargs renice -n 10 -p; true', { stdio: 'ignore', shell: '/bin/bash' });
  await abre('cargado', 0);
  await lista();
  carga.forEach((p) => p.kill('SIGKILL'));
  await sleep(500);
  r = await resumen();
  console.log('  nuevo, procesador cargado:', JSON.stringify(r));
  ok(r.abre > 2600 || r, 'con el procesador cargado, abre despacio de verdad');
  ok((r.preparando >= 1950 && r.preparando < r.abre) || r, 'y dice que se está preparando');
});
