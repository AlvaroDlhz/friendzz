// Lo que se inyecta antes de la página: apunta instantes y permite parar el reloj.
// PERF: el Chrome sin ventana puede dibujar por software; se quita la exigencia de tarjeta gráfica.
export const PERF = `{const o=HTMLCanvasElement.prototype.getContext;HTMLCanvasElement.prototype.getContext=function(t,a){return o.call(this,t,t==='webgl'?{...a,failIfMajorPerformanceCaveat:false,preserveDrawingBuffer:true}:a)}}`;
export const RELOJ = `${PERF};window.__q=[];window.requestAnimationFrame=f=>{__q.push(f);return __q.length};window.__a=ms=>{const q=__q;window.__q=[];q.forEach(f=>f(1000+ms))};{const o=setTimeout;window.setTimeout=(f,ms,...r)=>o(f,ms>=600&&ms<=2100?1e8:ms,...r)}`;
export const MARCAS = `window.__m={};new MutationObserver(()=>{const n=performance.now();
 if(!__m.lista&&document.querySelector('.shell'))__m.lista=n;
 const c=document.querySelector('body>canvas');if(c&&!__m.telon){__m.telon=n;const f=document.querySelector('.frame');new MutationObserver(()=>{if(f.style.opacity==='0'&&!__m.empieza)__m.empieza=performance.now()}).observe(f,{attributes:true})}
 if(__m.telon&&!c&&!__m.fin)__m.fin=n;}).observe(document,{childList:true,subtree:true});
 window.__l=[];new PerformanceObserver(l=>l.getEntries().forEach(e=>__l.push([Math.round(e.startTime),Math.round(e.duration)]))).observe({type:'longtask',buffered:true});`;
export const CANVAS = `!!document.querySelector('body>canvas')`;
