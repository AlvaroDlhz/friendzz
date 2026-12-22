import { serve, launch, open, until, sleep, S, DIST, GPU } from './lib.mjs';
import { PERF, MARCAS, CANVAS } from './marca.mjs';
const web = await serve(5291, DIST); const PARTE = process.argv[2]; const chrome = await launch(S + '/chrome', GPU);
const CTX = `;{const o=HTMLCanvasElement.prototype.getContext;HTMLCanvasElement.prototype.getContext=function(t,a){const g=o.call(this,t,a);if(t==='webgl')window.__gl=g;return g}}`;
const say = (n, ok, x = '') => { if (!ok) process.exitCode = 1; console.log(ok ? '✓' : '✗', n, x); };
const URL0 = 'http://album.localhost:5291/?red=local';
const en = (p) => until('que empiece', () => p.run('!!__m.empieza'), 30, 20);
const libre = `!document.querySelector('body>canvas') && document.querySelector('.frame').style.opacity===''`;
const abre = (o = {}, url = URL0) => open(chrome, url, { ...o, before: PERF + CTX + ';' + MARCAS + (o.mas ?? '') });
const centro = (p, e) => p.run(`(()=>{const r=(${e}).getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
let k = 0; const caso = async (n, f, tope = false) => { if (PARTE && !tactil && (k++ % 2) !== +PARTE - 1) return; web.dist = tope ? DIST : process.env.SINTOPE; try { await f(); } catch (e) { say(n, false, e.message); } };
const BTN = `[...document.querySelectorAll('.home button')].find(b=>b.textContent.includes('Añadir contacto'))`;
const tactil = PARTE === 'tactil';
const dedo = async (p, puntos) => { for (const [type, at] of puntos) await p.send('Input.dispatchTouchEvent', { type, touchPoints: at ? [{ x: at[0], y: at[1] }] : [] }); };
try {
  if (tactil) for (const [n, w, h] of [['vertical', 820, 1180], ['horizontal', 1180, 820]]) {
    await caso(n, async () => { const p = await abre({ w, h, dpr: 2, tactil }); await en(p); await sleep(300); say(`${n}: aspecto de tableta`, await p.run('document.documentElement.dataset.tablet !== undefined')); const at = await centro(p, BTN);
      await dedo(p, [['touchStart', at], ['touchEnd']]); await sleep(300); await p.shot(`toque-${n}`); say(`${n}: el toque la salta y abre lo pulsado`, await p.run(`${libre}&&!!document.querySelector('dialog[open]')`), p.errors); await p.close(); });
    await caso(n + ' girar', async () => { const p = await abre({ w, h, dpr: 2, tactil }); await en(p); await sleep(300); await p.send('Emulation.setDeviceMetricsOverride', { width: h, height: w, screenWidth: h, screenHeight: w, deviceScaleFactor: 2, mobile: true }); await sleep(300); await p.shot(`girada-${n}`); say(`${n}: girarla la salta`, await p.run(libre), p.errors); await p.close(); });
  } else {
  await caso('tecla', async () => { const p = await abre(); await en(p); await sleep(300);
    const ax = await p.send('Accessibility.getFullAXTree'); say('los lectores ven la app a mitad', ax.nodes.some((n) => n.role?.value === 'button' && n.name?.value.includes('Añadir contacto')), ax.nodes.length + ' nodos');
    await p.run(`document.querySelector('.shell input').focus()`); say('admite el foco a mitad', await p.run(`document.activeElement.tagName==='INPUT'`));
    say('sigue en marcha tras el foco', await p.run(CANVAS));
    await p.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'j', code: 'KeyJ', windowsVirtualKeyCode: 74, text: 'j' }); await sleep(60);
    say('la tecla la salta y se escribe', await p.run(`${libre}&&document.querySelector('.shell input').value==='j'`)); say('memoria de la tarjeta liberada', await p.run('__gl.isContextLost()&&__gl.canvas.width<=1'), p.errors); await p.close(); });
  await caso('clic', async () => { const p = await abre(); await en(p); await sleep(300); const [x, y] = await centro(p, BTN);
    for (const type of ['mousePressed', 'mouseReleased']) await p.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 }); await sleep(150);
    say('el clic la salta y abre lo pulsado', await p.run(`${libre}&&!!document.querySelector('dialog[open]')`), p.errors); await p.close(); });
  await caso('rueda', async () => { const p = await abre(); await en(p); await sleep(300); const [x, y] = await centro(p, `document.querySelector('.rail')`);
    await p.send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY: 200 }); await sleep(400);
    say('la rueda la salta y desplaza', await p.run(`${libre}&&[...document.querySelectorAll('.rail,.rail *')].some(e=>e.scrollTop>50)`), p.errors); await p.close(); });
  await caso('tamaño', async () => { const p = await abre(); await en(p); await p.send('Emulation.setDeviceMetricsOverride', { width: 1100, height: 700, deviceScaleFactor: 1, mobile: false }); await sleep(200); say('cambio de tamaño', await p.run(libre)); await p.close(); });
  const sin = async (n, o, tope) => caso(n, async () => { const p = await abre(o); await until('app', () => p.run('!!__m.lista'), 30, 20); await sleep(tope); if (tope > 300) await until('que se vaya el telón', () => p.run(libre), 8, 20).catch(() => {}); const m = await p.run('__m'); const dura = m.telon ? m.fin - m.telon : 0; say(n, (await p.run(libre)) && (tope > 300 ? dura < 4500 : !m.telon), `telón ${m.telon ? Math.round((m.fin ?? NaN) - m.telon) + ' ms' : 'nunca'} ${m.empieza ? '(llegó a empezar)' : ''} ${p.errors}`); await p.close(); }, !/mitad/.test(n));
  await sin('movimiento reducido', { reduced: true }, 300);
  await sin('pestaña en segundo plano', { mas: `;Object.defineProperty(document,'hidden',{get:()=>true})` }, 300);
  await sin('sin WebGL', { mas: `;{const o=HTMLCanvasElement.prototype.getContext;HTMLCanvasElement.prototype.getContext=function(t,a){return t==='webgl'?null:o.call(this,t,a)}}` }, 300);
  await sin('la foto falla', { mas: `;XMLSerializer.prototype.serializeToString=()=>'<roto'` }, 700);
  await sin('la foto no acaba nunca', { mas: `;HTMLImageElement.prototype.decode=()=>new Promise(()=>{})` }, 1100);
  await sin('el sombreador no compila', { mas: `;WebGLRenderingContext.prototype.getProgramParameter=()=>false` }, 900);
  await sin('el navegador deja de pintar', { mas: `;window.requestAnimationFrame=()=>1` }, 3300);
  await sin('pierde la tarjeta a mitad', { mas: `;setInterval(()=>{if(__m.empieza&&!window.__x){__x=1;__gl.getExtension('WEBGL_lose_context').loseContext()}},50)` }, 1700);
  await caso('ocultar a mitad', async () => { const p = await abre(); await en(p); await p.run(`document.dispatchEvent(new Event('visibilitychange'))`); say('se oculta a mitad: termina', await p.run(libre)); await p.close(); });
  await caso('primera vez', async () => { const p = await abre({}, `http://nuevo${Date.now()}.localhost:5291/?red=local`);
    await until('portada', () => p.run(`document.querySelectorAll('button').length>0`)); say('portada sin telón', !(await p.run(CANVAS)));
    await p.run(`[...document.querySelectorAll('button')].find(b=>/Abrir friendzz/.test(b.textContent)).click()`);
    await until('nombre', () => p.run(`!!document.querySelector('#app input')`)); await sleep(300); say('el nombre tiene el foco', await p.run(`document.activeElement.tagName==='INPUT'`));
    await p.send('Input.insertText', { text: 'Alex' }); await p.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' }); await p.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
    await en(p); say('entra animada tras escribir el nombre', true); await until('fin', () => p.run(libre), 5); say('y termina', true, p.errors); await p.close(); });
  }
} finally { await chrome.close(); web.close(); }
