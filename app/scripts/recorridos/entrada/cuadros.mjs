// node cuadros.mjs <perfil> <ancho> <alto> [aviso|scroll|tactil|-] [densidad] → fotos en instantes exactos y diferencia final
import { serve, launch, open, until, sleep, S, DIST, GPU } from './lib.mjs';
import { RELOJ, CANVAS } from './marca.mjs';
import { readFileSync, writeFileSync } from 'node:fs';
import { compare, read } from '../comun/png.mjs';
const [who, W, H, extra0 = '', dpr = 1] = process.argv.slice(2); const extra = extra0 === '-' ? '' : extra0; const n = `${who}-${W}${extra}${dpr > 1 ? 'x' + dpr : ''}`;
const web = await serve(5291, process.env.SINTOPE); const chrome = await launch(S + '/chrome', GPU);
try {
  const p = await open(chrome, `http://${who}.localhost:5291/?red=local`, { w: +W, h: +H, dpr: +dpr, tactil: extra === 'tactil', before: RELOJ + (extra === 'scroll' ? `;new MutationObserver((_,o)=>{const s=document.querySelector('.shell');if(!s)return;o.disconnect();for(const e of s.querySelectorAll('*'))if(e.scrollHeight>e.clientHeight+20&&/auto|scroll/.test(getComputedStyle(e).overflowY)){e.scrollTop=137;console.log('SCROLL',e.className,e.scrollTop)}}).observe(document,{childList:true,subtree:true})` : '') + (extra === 'aviso' ? `;{const o=Worker.prototype.postMessage;const P=Worker;window.Worker=function(...a){const w=new P(...a);const post=w.postMessage.bind(w);const ids=new Set();w.postMessage=(m,t)=>{if(m.cmd==='outdated')ids.add(m.id);post(m,t)};let h;Object.defineProperty(w,'onmessage',{set(f){h=f;w.addEventListener('message',e=>{if(e.data.kind==='result'&&ids.has(e.data.id)&&e.data.ok)f({data:{...e.data,value:'true'}});else f(e)})}});return w}}` : '') });
  await until('que empiece', () => p.run(`document.querySelector('.frame')?.style.opacity==='0'`));
  const gl = await p.run(`(()=>{const g=document.createElement('canvas').getContext('webgl');const e=g.getExtension('WEBGL_debug_renderer_info');return g.getParameter(e.UNMASKED_RENDERER_WEBGL)})()`);
  await p.run('__a(0)');
  for (const ms of [130, 300, 420, 560, 700, 850, 1050, 1390]) { await p.run(`__a(${ms})`); await sleep(80); await p.shot(`${n}-${ms}`); }
  await p.run('__a(5000)'); await sleep(300); await p.shot(`${n}-real`);
  const [last, real] = ['1390', 'real'].map((x) => read(readFileSync(`${process.env.SALIDA}/${n}-${x}.png`)));
  const c = compare(real, last, real); writeFileSync(`${process.env.SALIDA}/${n}-dif.png`, c.picture ?? '');
  const diff = `${c.changed} en ${c.box}`;
  const tableta = (await p.run('document.documentElement.dataset.tablet !== undefined')) === (extra === 'tactil');
  // Al acabar, la foto y la app son lo mismo salvo el trazo de las letras.
  const igual = c.changed < real.width * real.height * 0.1;
  const fuera = tableta && igual && !(await p.run(CANVAS)); if (!fuera || p.errors.length) process.exitCode = 1;
  console.log(fuera && !p.errors.length ? '✓' : '✗', n, gl, '| telón fuera', fuera, '| aspecto', tableta ? 'el que toca' : 'EQUIVOCADO', '| sin salto al acabar', igual, '| píxeles distintos', diff, p.errors);
} finally { await chrome.close(); web.close(); }
