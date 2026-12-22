import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, request } from 'node:http';
import { extname, join, normalize } from 'node:path';
import { tmpdir } from 'node:os';
import { D, NUEVA, sleep, until, connect, page, MICHOOK } from './lib.mjs';
const NEW=process.env.SIRVE??NUEVA;const PUB=NEW;
const T={'.html':'text/html; charset=utf-8','.js':'text/javascript','.css':'text/css','.wasm':'application/wasm','.json':'application/json','.png':'image/png','.woff2':'font/woff2'};
const headers=JSON.parse(readFileSync(NEW+'/vercel.json')).headers.find(h=>h.source==='/(.*)').headers;
let modo='antes';const server=createServer((q,r)=>{const m=/^\/__modo\/(\w+)/.exec(q.url);if(m){modo=m[1];return r.end(modo)}
 if(modo==='dev'){const x=request({host:'localhost',port:5173,path:q.url,method:q.method,headers:{...q.headers,host:'localhost:5173'}},y=>{r.writeHead(y.statusCode,{...y.headers,'cache-control':'no-store'});y.pipe(r)});x.on('error',()=>r.writeHead(502).end());q.pipe(x);return}
 const NEWD=modo==='ahora'?D+'/ahora':NEW+'/dist';const host=q.headers.host.split('.')[0];const dist=NEWD;const path=decodeURIComponent(new URL(q.url,'http://x').pathname);for(const h of headers)r.setHeader(h.key,h.value);r.setHeader('Cache-Control','no-store');
 if(path==='/vacia'){r.setHeader('Content-Type','text/html');return r.end('<!doctype html><title>x</title>')}
 const f=join(dist,normalize(path==='/'?'/index.html':path));if(!existsSync(f))return r.writeHead(404).end();r.setHeader('Content-Type',T[extname(f)]??'application/octet-stream');r.end(readFileSync(f))});
await new Promise(o=>server.listen(0,'127.0.0.1',o));const port=server.address().port;
const work=mkdtempSync(join(tmpdir(),'friendzz-tab-'));
const child=spawn(process.env.CHROME??'google-chrome',['--headless=new',...(process.env.CI?['--no-sandbox','--disable-dev-shm-usage']:[]),'--remote-debugging-port=0',`--user-data-dir=${work}`,'--no-first-run','--use-fake-device-for-media-stream','--autoplay-policy=user-gesture-required','--mute-audio','--window-size=1440,900','--disable-background-timer-throttling','--disable-renderer-backgrounding','--disable-backgrounding-occluded-windows','about:blank'],{stdio:'ignore'});
const pf=work+'/DevToolsActivePort';const [p2,route]=await until('chrome',()=>existsSync(pf)&&readFileSync(pf,'utf8').split('\n').length>1&&readFileSync(pf,'utf8').split('\n'));
const wsUrl=`ws://127.0.0.1:${p2}${route}`;const c=await connect(wsUrl);
const tab=async(url,hook)=>{const {targetId}=await c.send('Target.createTarget',{url:'about:blank'});const p=await page(c,targetId);if(hook)await p.send('Page.addScriptToEvaluateOnNewDocument',{source:MICHOOK});await p.send('Page.navigate',{url});await until('carga',()=>p.run('location.href!=="about:blank"&&document.readyState==="complete"'));return p};
const url=(h,x='/vacia')=>`http://${h}.localhost:${port}${x}`;
async function person(h){const dist=(h==='pub'?PUB:NEW)+'/dist/assets';const w=readdirSync(dist).find(f=>/^worker-.*\.js$/.test(f));const p=await tab(url(h));
 await p.run(`new Promise((ok,no)=>{const w=new Worker('/assets/${w}',{type:'module',name:'public'});const m=new Map();let n=1;window.order=(cmd,args)=>new Promise((o,x)=>{m.set(n,[o,x]);w.postMessage({kind:'call',id:n++,cmd,args})});w.onmessage=({data:d})=>{if(d.kind==='ready')ok();if(d.kind==='failed')no(new Error(d.error));if(d.kind==='result'){const [o,x]=m.get(d.id);m.delete(d.id);d.ok?o(d.value):x(new Error(d.error))}}})`);
 return {...p,call:async(cmd,a={})=>JSON.parse(await p.run(`order(${JSON.stringify(cmd)},${JSON.stringify(a)})`))}}
const [ana,leo]=await Promise.all(['ana','leo'].map(person));
await Promise.all([[ana,'Ana'],[leo,'Leo']].map(([p,name])=>p.call('setName',{name})));
await ana.call('createServer',{name:'Prueba'});const chat=(await ana.call('servers'))[0].id;
await ana.call('createChannel',{server:chat,name:'otro',kind:'text'});await ana.call('createChannel',{server:chat,name:'voz',kind:'voice'});
for(const p of [leo])await p.call('joinServer',{code:await ana.call('createInvite',{server:chat})});
await until('miembros',async()=>(await ana.call('members',{server:chat})).length===2,60);
const chans=await ana.call('channels',{server:chat});
for(const p of [leo])await until('canales',async()=>(await p.call('channels',{server:chat})).length===chans.length,60);
await leo.call('addContact',{code:await ana.call('friendCode')});
await until('contacto',async()=>(await leo.call('contacts')).length>0,40);
await ana.call('addContact',{code:await leo.call('friendCode')});
for(const n of ['Senderismo','Familia'])await ana.call('createServer',{name:n});
const ch=chans[0].id;const say=async(p,text)=>{await p.call('sendMessage',{chat,channel:ch,text});await sleep(250)};
await say(ana,'Mensaje con conversación');await say(leo,'¿Al final vamos el sábado? He mirado el tiempo y da sol toda la mañana.');await say(leo,'Podemos salir a las nueve.');await say(ana,'Perfecto. Dibujo la ruta en el tablero y la vemos entre todos.');await say(leo,'Genial, yo llevo el café.');
await ana.call('addBoard',{chat,channel:ch}).catch(e=>console.log('openBoard',e.message));
const base={color:'#ededed',size:3};const it=[{id:'00000000000000000000000000000001',t:'rect',x:-260,y:-120,w:180,h:110,...base,z:1},{id:'00000000000000000000000000000002',t:'ellipse',x:60,y:-140,w:170,h:120,...base,color:'#9fd0ab',z:2},{id:'00000000000000000000000000000003',t:'arrow',x:-70,y:-65,w:120,h:-10,...base,z:3},{id:'00000000000000000000000000000004',t:'text',x:-230,y:-85,w:120,h:30,text:'Salida 9:00',...base,size:20,z:4},{id:'00000000000000000000000000000005',t:'text',x:100,y:-95,w:90,h:30,text:'Mirador',...base,size:20,z:5}];
await ana.call('boardPut',{chat,channel:ch,items:it.map(({id,...x})=>({id,data:JSON.stringify(x)}))}).catch(e=>console.log('boardPut',e.message));
await until('mensaje',async()=>(await leo.call('messages',{chat,channel:chans[0].id,limit:9})).length>=5,60);
await sleep(1500);
for(const [h,p] of [['ana',ana]]){await c.send('Target.closeTarget',{targetId:p.targetId});const u=await tab(url(h),true);await u.send('Emulation.setDeviceMetricsOverride',{width:1440,height:900,deviceScaleFactor:1,mobile:false});await u.send('Emulation.setFocusEmulationEnabled',{enabled:true});await u.run(`localStorage.setItem('friendzz.idioma','es')`);await u.send('Page.navigate',{url:url(h,'/')});await until('interfaz '+h,()=>u.run('!!document.querySelector(".shell")'),60)}
writeFileSync(D+'/state.json',JSON.stringify({ws:wsUrl,port,chat,chans,work,pid:child.pid}));console.log('LISTO',port);
const bye=async()=>{await Promise.race([c.send('Browser.close').catch(()=>{}),sleep(3000)]);child.kill('SIGKILL');await sleep(800);rmSync(work,{recursive:true,force:true,maxRetries:5,retryDelay:200});process.exit()};
process.on('SIGTERM',bye);process.on('SIGINT',bye);setTimeout(bye,3*3600e3);
