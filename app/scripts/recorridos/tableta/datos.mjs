// Lo que hay guardado, leído con el motor de una versión y sin su interfaz.
import {readdirSync} from 'node:fs';import {sleep,until} from './lib.mjs';
/** Cambian solos, sin que se guarde nada distinto: quién está conectado y desde cuándo. */
const VIVO=new Set(['online','lastSeen','last_seen','latency','playing','speaking','connected']);
const limpio=(v)=>Array.isArray(v)?v.map(limpio):v&&typeof v==='object'?Object.fromEntries(Object.entries(v).filter(([k])=>!VIVO.has(k)).sort(([x],[y])=>x<y?-1:1).map(([k,w])=>[k,limpio(w)])):v;
export async function datos(a,host,dist){
 await a.send('Page.navigate',{url:`http://${host}.localhost:${a.port}/vacia`});await until('vacía',()=>a.run(`location.pathname==='/vacia'&&document.readyState==='complete'`));await sleep(1500);
 const w=readdirSync(dist+'/assets').find(f=>/^worker-.*\.js$/.test(f));
 await a.run(`new Promise((ok,no)=>{const w=new Worker('/assets/${w}',{type:'module',name:'public'});const m=new Map();let n=1;window.__motor=w;window.order=(cmd,args)=>new Promise((o,x)=>{m.set(n,[o,x]);w.postMessage({kind:'call',id:n++,cmd,args})});w.onmessage=({data:d})=>{if(d.kind==='ready')ok();if(d.kind==='failed')no(new Error(d.error));if(d.kind==='result'){const [o,x]=m.get(d.id);m.delete(d.id);d.ok?o(d.value):x(new Error(d.error))}};setTimeout(()=>no(new Error('el motor no arranca')),30000)})`);
 const lee=async(cmd,x={})=>{const r=await a.run(`order(${JSON.stringify(cmd)},${JSON.stringify(x)}).catch(e=>JSON.stringify('no: '+e.message))`);return limpio(JSON.parse(r))};
 const out={};let piezas=0;const pon=(k,v)=>{out[k]=v;if(Array.isArray(v))piezas+=v.length};
 for(const c of ['me','contacts','servers','drafts'])pon(c,await lee(c));
 for(const s of out.servers){pon(`${s.name}/miembros`,await lee('members',{server:s.id}));const canales=await lee('channels',{server:s.id});pon(`${s.name}/canales`,canales);
  for(const c of canales){const T={chat:s.id,channel:c.id};for(const [n,cmd,x] of [['mensajes','messages',{limit:500}],['tablero','board',{}],['tareas','tasks',{}],['calendario','calendar',{}],['wiki','wiki',{}]])pon(`${s.name}/${c.name}/${n}`,await lee(cmd,{...T,...x}))}}
 await a.run(`window.__motor.terminate()`);await sleep(800);return {out,piezas}}
/** En qué se diferencian, por su nombre. */
export const distintos=(x,y)=>[...new Set([...Object.keys(x),...Object.keys(y)])].filter(k=>JSON.stringify(x[k])!==JSON.stringify(y[k]));
