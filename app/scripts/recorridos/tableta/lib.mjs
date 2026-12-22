import { readFileSync, writeFileSync } from 'node:fs';
import { mkdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
/** Los guiones y sus archivos de muestra. */
export const AQUI=fileURLToPath(new URL('.',import.meta.url)).replace(/\/$/,'');
/** Capturas y estado: fuera del repositorio. */
export const D=process.env.SALIDA??AQUI+'/salida';mkdirSync(D,{recursive:true});
/** Carpeta `app` de la rama y de la versión anterior, ya compiladas (con `dist` y `vercel.json`). */
export const NUEVA=process.env.NUEVA;export const BASE=process.env.BASE;
export const sleep=(ms)=>new Promise(r=>setTimeout(r,ms));
export async function until(what,test,s=20){const end=Date.now()+s*1000;let last;while(Date.now()<end){try{last=await test();if(last)return last}catch(e){last=e.message}await sleep(120)}throw new Error(`no llegó a pasar: ${what} (${JSON.stringify(last)})`)}
export async function connect(wsUrl){const ws=new WebSocket(wsUrl);await new Promise((o,n)=>{ws.onopen=o;ws.onerror=n});let n=1;const w=new Map(),subs=[];
 ws.onmessage=({data})=>{const m=JSON.parse(data);if(m.id){const [o,x]=w.get(m.id);w.delete(m.id);m.error?x(new Error(m.error.message)):o(m.result)}else subs.forEach(f=>f(m))};
 const send=(method,params={},sessionId)=>new Promise((o,x)=>{w.set(n,[o,x]);ws.send(JSON.stringify({id:n++,method,params,sessionId}))});
 return {send,on:f=>subs.push(f),close:()=>ws.close()}}
export async function page(c,targetId){const {sessionId}=await c.send('Target.attachToTarget',{targetId,flatten:true});const send=(m,p)=>c.send(m,p,sessionId);const errors=[];
 c.on(m=>{if(m.sessionId!==sessionId)return;if(m.method==='Runtime.exceptionThrown')errors.push(m.params.exceptionDetails.exception?.description??m.params.exceptionDetails.text);if(m.method==='Runtime.consoleAPICalled'&&m.params.type==='error')errors.push('console: '+m.params.args.map(a=>a.value??a.description).join(' '))});
 await send('Runtime.enable');await send('Page.enable');
 const run=async(e)=>{const r=await send('Runtime.evaluate',{expression:e,awaitPromise:true,returnByValue:true,userGesture:true});if(r.exceptionDetails)throw new Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);return r.result.value};
 const pt=async(sel)=>until('ver '+sel,()=>run(`(()=>{const f=${sel.startsWith('(')?sel:`document.querySelector(${JSON.stringify(sel)})`};if(!f)return null;f.scrollIntoView({block:'nearest'});const r=f.getBoundingClientRect();return r.width?[r.x+r.width/2,r.y+r.height/2]:null})()`),8);
 const click=async(sel,button='left')=>{const [x,y]=await pt(sel);await send('Input.dispatchMouseEvent',{type:'mouseMoved',x,y});for(const type of ['mousePressed','mouseReleased'])await send('Input.dispatchMouseEvent',{type,x,y,button,clickCount:1})};
 const KEYS={Escape:27,Enter:13,Tab:9,ArrowRight:39,ArrowLeft:37,' ':32};
 const key=async(k,mods=0)=>{const b={key:k,code:k===' '?'Space':k,windowsVirtualKeyCode:KEYS[k],modifiers:mods};await send('Input.dispatchKeyEvent',{type:'keyDown',...b,...(k==='Enter'?{text:'\r'}:k===' '?{text:' '}:{})});await send('Input.dispatchKeyEvent',{type:'keyUp',...b})};
 const type=(text)=>send('Input.insertText',{text});
 const shot=async(name)=>{await send('Page.bringToFront');const {data}=await Promise.race([send('Page.captureScreenshot',{format:'png'}),sleep(8000).then(()=>{throw new Error('captura atascada '+name)})]);writeFileSync(`${D}/${name}.png`,Buffer.from(data,'base64'))};
 const live=()=>run('(window.__mics??[]).flatMap(s=>s.getTracks()).filter(t=>t.readyState==="live").length');
 const btn=(t,root='document')=>`([...${root}.querySelectorAll('button')].filter(b=>b.offsetParent).find(b=>b.ariaLabel===${JSON.stringify(t)}||b.title===${JSON.stringify(t)}||b.innerText.trim().split('\\n').some(l=>l.trim()===${JSON.stringify(t)})))`;
 const text=()=>run('document.body.innerText');
 return {send,run,click,key,type,shot,live,btn,text,errors,targetId,press:(t,b)=>click(btn(t),b)}}
export const state=()=>JSON.parse(readFileSync(D+'/state.json','utf8'));
export async function open(host){const s=state();const c=await connect(s.ws);const {targetInfos}=await c.send('Target.getTargets');let t=targetInfos.find(t=>t.type==='page'&&t.url.includes(`//${host}.localhost`))??targetInfos.find(t=>t.type==='page'&&/\.localhost/.test(t.url)&&!/vacia/.test(t.url));if(!t){console.log('AVISO: la prueba anterior dejó el navegador sin pestaña de la app; se abre otra');const url=`http://${host}.localhost:${s.port}/`;t=await c.send('Target.createTarget',{url});await sleep(1500)}const p=await page(c,t.targetId);const perm=(setting)=>c.send('Browser.setPermission',{permission:{name:'microphone'},setting,origin:`http://${host}.localhost:${s.port}`});const quiet=()=>until('sin avisos',()=>p.run(`(()=>{const f=[...document.querySelectorAll('textarea')].filter(t=>t.offsetParent).at(-1);if(!f)return true;const r=f.getBoundingClientRect();const e=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return e===f})()`),15);await p.send('Page.bringToFront');return {...p,c,s,perm,quiet,call:async(cmd,args={})=>JSON.parse(await p.run(`order(${JSON.stringify(cmd)},${JSON.stringify(args)})`))}}
export const MICHOOK=`(()=>{const o=navigator.mediaDevices?.getUserMedia?.bind(navigator.mediaDevices);if(!o)return;window.__mics=[];navigator.mediaDevices.getUserMedia=async(c)=>{const s=await o(c);window.__mics.push(s);return s}})()`;
let fails=0;export const ok=(name,v,extra='')=>{if(!v)fails++;console.log(v?'  bien':'✗ FALLA',name,extra)};
process.on('exit',()=>console.log(fails?`${fails} fallos`:'todo bien'));
