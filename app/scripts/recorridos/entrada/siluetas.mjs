// NUEVA=<app> node siluetas.mjs — cada carga dentro de la app, con su captura y el salto al llegar
import { serve, launch, open, until, sleep, S, DIST, GPU } from './lib.mjs';
import { PERF } from './marca.mjs';
const web = await serve(5291, DIST); const chrome = await launch(S + '/chrome', GPU);
const T = 1500, SK = `document.querySelector('.skeleton.shown:not(.ghost)')`;
const clic = (p, e) => p.run(`(()=>{const e=${e};if(!e)throw new Error('no está');e.click()})()`);
const txt = (sel, t) => `[...document.querySelectorAll('${sel}')].find(e=>(e.textContent+(e.title||'')+(e.ariaLabel||'')).includes(${JSON.stringify(t)}))`;
// Retrasa desde fuera lo que se pide para enseñar algo: la app es la de verdad.
const SLOW = ['artifacts','audioDevices','board','channels','emojis','games','gifs','invites','links','media','messages','security','stickerPacks','thread','videoDevices'];
const LENTA = `;{const o=Worker.prototype.postMessage;Worker.prototype.postMessage=function(m,...r){const s=window.__lento;if(s&&(m?.kind==='file'||m?.kind==='call'&&${JSON.stringify(SLOW)}.includes(m.cmd)))setTimeout(()=>o.call(this,m,...r),s);else o.call(this,m,...r)}};window.__copias=0;new MutationObserver((l)=>{for(const m of l)for(const n of m.addedNodes)if(n.classList?.contains('ghost'))__copias++}).observe(document,{childList:true,subtree:true})`;
const lento = async (p, ms) => { web.slow = ms; await p.run(`window.__lento=${ms}`); };
const mal = (...a) => { process.exitCode = 1; console.log('✗', ...a); };
// Las copias que se desvanecen duran 0,19 s: se cuentan al nacer, no mirando de vez en cuando.
// Y desde antes de la captura: con el fondo borroso de una ventana tarda, y el contenido puede llegar mientras.
async function sitio(p, n, act) { try { await act(); await until('silueta', () => p.run(`!!${SK}`), 4, 20); await sleep(700); const said = await p.run(`[...document.querySelectorAll('.said')].filter(e=>e.textContent).length`);
    const box = await p.run(`(()=>{const r=${SK}.getBoundingClientRect();return [r.width,r.height].map(Math.round).join('x')})()`); if (n === 'fotos') await p.run(`window.__piezas=[...document.querySelectorAll('.skeleton.feed .tile')].map(e=>e.getBoundingClientRect()).map(r=>[r.x,r.y,r.height])`); await p.run('window.__copias=0'); await p.shot('s-' + n); await until('contenido', () => p.run(`!${SK}`), 12, 15); await sleep(450); const g = await p.run('__copias');
    await p.shot('s-' + n + '-llega'); if (n === 'fotos') { const d = await p.run(`(()=>{const now=[...document.querySelectorAll('.media-view .col .tile:not(.grain)')].map(e=>e.getBoundingClientRect());return Math.max(...__piezas.map((a,i)=>{const b=now.find(b=>Math.abs(a[0]-b.x)<2&&Math.abs(a[1]-b.y)<2);return b?Math.abs(a[2]-b.height):999}))})()`); if (d > 2) mal('Multimedia: salta', d); else console.log('✓ Multimedia: las piezas no se mueven'); }
    if (said !== 1 || (g === 0 && n !== 'tablero')) mal(n, 'avisos', said, 'copias', g); console.log(said === 1 && (g || n === 'tablero') ? '✓' : '·', n, box, '| avisos «Cargando»:', said, '| se disuelve:', g > 0, '| restos:', await p.run(`document.querySelectorAll('.ghost').length`)); } catch (e) { mal(n, e.message.split('\n')[0]); await p.shot('s-' + n + '-fallo'); } }
try {
  const p = await open(chrome, `http://album.localhost:5291/?red=local`, { before: PERF + LENTA });
  await until('app', () => p.run(`!!document.querySelector('.shell')`), 40); await p.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Shift', code: 'ShiftLeft' }); await sleep(300); await lento(p, T);
  await sitio(p, 'servidor', () => clic(p, txt('.rail button', 'Cine de los jueves')));
  await until('chat', () => p.run(`!!document.querySelector('.skeleton.messages')`), 5, 20).catch(() => {}); await sleep(600); await p.shot('s-mensajes'); await until('mensajes', () => p.run(`!!document.querySelector('.messages:not(.skeleton) .msg, article.msg')`), 12); await sleep(400); await p.shot('s-mensajes-llega');
  await sitio(p, 'fotos', () => clic(p, txt('header [role=tab]', 'Multimedia')));
  await clic(p, txt('header [role=tab]', 'Chat')).catch(() => {});
  await sitio(p, 'tablero', () => clic(p, txt('header [role=tab]', 'Tablero'))); await clic(p, txt('header [role=tab]', 'Chat')); await sleep(200);
  for (const [n, t] of [['emojis', 'Emojis'], ['gifs', 'GIFs'], ['stickers', 'Stickers'], ['gifs-otra-vez', 'GIFs']]) await sitio(p, n, async () => { if (n === 'emojis') await clic(p, txt('.composer button', 'emoji') + '||' + txt('.composer button', 'Emoji')); await sleep(60); if (n !== 'emojis') await clic(p, txt('.picker [role=tab], [role=dialog] [role=tab], [role=tab]', t)); });
  await p.run(`document.activeElement?.blur()`); await clic(p, txt('.composer button', 'emoji') + '||' + txt('.composer button', 'Emoji')); await sleep(300);
  try { await clic(p, `document.querySelector('article button.media')`); await until('hueco', () => p.run(`!!document.querySelector('.hollow')`), 3, 20); await sleep(700); await p.shot('s-visor'); await until('foto', () => p.run(`!document.querySelector('.hollow')`), 6, 15); await sleep(200); await p.shot('s-visor-llega'); console.log('✓ visor'); } catch (e) { mal('visor', e.message); await p.shot('s-visor-fallo'); }
  await p.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 }); await sleep(200);
  await sitio(p, 'ajustes-voz', async () => { await clic(p, txt('.rail button', 'Ajustes')); await sleep(100); await clic(p, txt('dialog [role=tab]', 'Voz')); });
  await sitio(p, 'ajustes-seguridad', () => clic(p, txt('dialog [role=tab]', 'Seguridad')));
  await sitio(p, 'licencias', async () => { await clic(p, txt('dialog [role=tab]', 'Acerca de')); await sleep(100); await clic(p, txt('dialog button', 'icencias')); });
  await p.run(`document.querySelector('dialog[open]')?.close()`); web.slow = 0; await p.run(`location.reload()`); await sleep(500); await until('app', () => p.run(`!!document.querySelector('.shell')`), 40); await sleep(300); await p.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Shift', code: 'ShiftLeft' }); await lento(p, T);
  await clic(p, txt('.rail button', 'Cine de los jueves')); await sleep(5000);
  await sitio(p, 'invitaciones', async () => { await clic(p, txt('.sidebar button', 'Ajustes')); await sleep(150); await clic(p, txt('dialog [role=tab]', 'Invitaciones')); });
  if (p.errors.length) mal('errores', p.errors); web.slow = 0; await p.close();
  // Mensajes antiguos: el que se lee no se mueve.
  const q = await open(chrome, `http://muchos.localhost:5291/?red=local`, { before: PERF + LENTA }); await until('app', () => q.run(`!!document.querySelector('.shell')`), 40); await q.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Shift', code: 'ShiftLeft' }); await sleep(200);
  await clic(q, txt('.rail button', 'Cine de los jueves')); await until('mensajes', () => q.run(`document.querySelectorAll('article').length>40`), 12); await sleep(300);
  await lento(q, 1000); await q.run(`(()=>{const s=document.querySelector('.scroller');s.scrollTop=0;const m=[...document.querySelectorAll('article')][3];window.__k=m;window.__y=[];const f=()=>{__y.push(Math.round(m.getBoundingClientRect().top));requestAnimationFrame(f)};f()})()`); await sleep(100);
  await clic(q, `document.querySelector('.older:not(.skeleton)')`); await sleep(450); await q.shot('s-antiguos'); await until('que lleguen', () => q.run(`document.querySelectorAll('article').length>100`), 8, 20); await sleep(60); await q.shot('s-antiguos-disuelve'); await sleep(900); await q.shot('s-antiguos-llega');
  const ys = await q.run(`Math.max(...__y.slice(3))-Math.min(...__y.slice(3))`); if (ys > 1 || q.errors.length) mal('antiguos: se mueve', ys); console.log('antiguos: posiciones del mensaje que se lee', await q.run(`[...new Set(__y)].join(',')`), 'mensajes', await q.run(`document.querySelectorAll('article').length`), q.errors);
  await q.close();
  // Sin retraso: no debe salir nada.
  const r = await open(chrome, `http://album.localhost:5291/?red=local`, { before: PERF + `;window.__s=0;new MutationObserver(()=>{if(document.querySelector('.skeleton.shown'))__s++}).observe(document,{childList:true,subtree:true,attributes:true})` }); await until('app', () => r.run(`!!document.querySelector('.shell')`), 40); await sleep(2200);
  await clic(r, txt('.rail button', 'Cine de los jueves')); await until('mensajes', () => r.run(`!!document.querySelector('article.msg')`), 12, 20); if (r.errors.length) mal('carga normal'); console.log('carga normal: siluetas vistas', await r.run('__s'), r.errors); await r.close();
} finally { await chrome.close(); web.close(); }
