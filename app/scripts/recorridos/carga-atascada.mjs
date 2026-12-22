// Una descarga del arranque se atasca: con `sw.js` parado la app abre igual y
// los adjuntos salen al llegar; con el motor parado se avisa y se puede
// reintentar sin perder nada. Con perfil nuevo y con uno de la web publicada.
// necesita: app/src/components/Updating.svelte
// partes: ordenador tableta telefono
const { PARTE = 'ordenador' } = process.env;
// La primera versión es la de main, que es la que crea el perfil.
process.argv.splice(2, 2, process.argv[3], process.argv[2]);
const { ok, recorrido, sleep } = await import('./comun/recorrido.mjs');

const TARDA = /^Está tardando más de lo normal/;
const AVISO = `[...document.querySelectorAll('main [role=status] p')].map((e) => e.innerText)`;
const REINTENTAR = `[...document.querySelectorAll('main [role=status] button')].find((b) => b.innerText === 'Reintentar')`;
const RUEDA = `!!document.querySelector('main .spinner') && !document.querySelector('.shell')`;
const FATAL = `[...document.querySelectorAll('h1')].some((h) => h.innerText === 'No se pudo iniciar friendzz')`;
const NOMBRE = `[...document.querySelectorAll('h1')].some((h) => h.innerText === '¿Cómo quieres que te vean?')`;
const PORTADA = `[...document.querySelectorAll('nav button')].find((b) => /Abrir friendzz/.test(b.innerText))`;
/** Los adjuntos que tienen dirección, y si se ven. */
const ADJUNTOS = `[...document.querySelectorAll('.messages img')].filter((i) => i.src.includes('/archivo/')).map((i) => i.complete && i.naturalWidth > 0)`;

await recorrido(async ({ a, T, version, atasca, corta, averia, pedido }) => {
  const { run, hay } = a;
  const movil = { tableta: '', telefono: 'Mobile ' }[PARTE];
  if (movil !== undefined)
    await a.send('Emulation.setUserAgentOverride', {
      userAgent: `Mozilla/5.0 (Linux; Android 15; Pixel) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 ${movil}Safari/537.36`,
    });
  const medidas = {
    ordenador: [[1440, 900], [1024, 768], [1280, 800], [1920, 1080]],
    tableta: [[1180, 820], [820, 1180]],
    telefono: [[390, 844], [360, 640], [844, 390]],
  }[PARTE];
  const pon = ([w, h]) => (movil === undefined ? a.raton(w, h) : a.size(w, h));
  await pon(medidas[0]);

  const sitio = (host) => `http://${host}.localhost:${a.port}`;
  const abre = async (host) => {
    await a.go(`${sitio(host)}/vacia`);
    await a.go(`${sitio(host)}/`);
  };
  /** Segundos hasta que se cumple, o null. */
  const tarda = async (js, max) => {
    const t0 = Date.now();
    return (await hay(js, max)) ? (Date.now() - t0) / 1000 : null;
  };
  const orden = (cmd, args) => `window.order(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`;
  /** Un nodo suelto en la página vacía, con el perfil de Ana. */
  const nodo = async (work) => {
    await a.go(`${a.origin}/vacia`);
    await sleep(1000);
    await run(`(async () => {
      const html = await (await fetch('/')).text();
      const main = /src="([^"]*index-[^"]+\\.js)"/.exec(html)[1];
      const js = await (await fetch(main)).text();
      const w = (window.nodo = new Worker('/assets/' + /worker-[\\w-]+\\.js/.exec(js)[0], { type: 'module', name: 'public' }));
      const waiting = new Map();
      let next = 1;
      window.order = (cmd, args) => new Promise((ok, no) => {
        waiting.set(next, [ok, no]);
        w.postMessage({ kind: 'call', id: next++, cmd, args });
      });
      await new Promise((ok, no) => {
        w.onmessage = ({ data }) => {
          if (data.kind === 'ready') ok();
          if (data.kind === 'failed') no(new Error(data.error));
          if (data.kind !== 'result') return;
          const [good, bad] = waiting.get(data.id);
          data.ok ? good(JSON.parse(data.value)) : bad(new Error(data.error));
        };
      });
    })()`);
    const r = await work();
    await sleep(800);
    await run('nodo.terminate()');
    await sleep(500);
    return r;
  };
  const resumen = () =>
    nodo(() =>
      run(`(async () => {
        const at = ${JSON.stringify(T)};
        const list = await window.order('messages', { ...at, limit: 100 });
        return JSON.stringify({
          yo: (await window.order('me', {})).name,
          servidores: (await window.order('servers', {})).map((s) => s.name),
          contactos: (await window.order('contacts', {})).map((c) => c.name),
          mensajes: list.map((m) => [m.id, m.text, m.file?.id]),
          tablero: (await window.order('board', at)).length,
          borradores: (await window.order('drafts', {})).map((d) => d.text),
          packs: (await window.order('stickerPacks', {})).length,
        });
      })()`),
    );

  // El perfil, con la web publicada: una foto con la miniatura pequeña, que
  // obliga a enseñar el original, y un sticker.
  await nodo(() =>
    run(`(async () => {
      const at = ${JSON.stringify(T)};
      const png = async (w, h) => {
        const c = new OffscreenCanvas(w, h), g = c.getContext('2d');
        g.fillStyle = '#7fb2d6'; g.fillRect(0, 0, w, h);
        g.fillStyle = '#4d6b52'; g.fillRect(0, h / 2, w, h / 2);
        return new Uint8Array(await (await c.convertToBlob({ type: 'image/png' })).arrayBuffer());
      };
      const b64 = (b) => btoa(String.fromCharCode(...b));
      const sube = async (b) => {
        const upload = await window.order('uploadBegin', {});
        for (let i = 0; i < b.length; i += 30000) await window.order('uploadAppend', { upload, data: b64(b.subarray(i, i + 30000)) });
        return upload;
      };
      await window.order('sendFile', { ...at, text: 'La cumbre', upload: await sube(await png(900, 600)), name: 'cumbre.png', mime: 'image/png', width: 900, height: 600, thumb: b64(await png(30, 20)) });
      const stickers = [{ upload: await sube(await png(256, 256)), name: 'sol.png', mime: 'image/png', width: 256, height: 256 }];
      const pack = await window.order('stickerPackCreate', { name: 'Ruta', stickers });
      const [p] = await window.order('stickerPacks', {});
      await window.order('sendSticker', { ...at, pack, id: p.stickers[0].id });
      await window.order('setDraft', { ...at, text: 'Yo llevo el mapa' }).catch(() => {});
    })()`),
  );
  const antes = await resumen();
  console.log('  perfil:', antes.slice(0, 400));
  version('base');

  /** Abre el canal con la foto. */
  const canal = async () => {
    const pulsa = (sel, text) =>
      run(`[...document.querySelectorAll('${sel}')].find((b) => b.offsetWidth && (b.title + b.ariaLabel + b.textContent).includes('${text}'))?.click()`);
    if (!(await run(`!!document.querySelector('.messages')?.offsetWidth`))) {
      if (await run(`!!document.querySelector('.phone-tabs')`)) await run(`document.querySelector('.phone-tabs button:nth-child(3)')?.click()`);
      await sleep(600);
      await pulsa('.rail .row', 'Prueba');
      await sleep(1200);
      if (!(await run(`!!document.querySelector('.messages')?.offsetWidth`))) await pulsa('.sidebar .channels .row', 'general');
    }
    return hay(`!!document.querySelector('.messages .sticker')?.offsetWidth`, 20);
  };
  const sinSW = async () => {
    await a.go(`${a.origin}/vacia`);
    await run(`navigator.serviceWorker.getRegistrations().then((l) => Promise.all(l.map((r) => r.unregister())))`);
  };

  // ── `sw.js` atascado, con el perfil de antes ──
  await sinSW();
  let suelta = atasca(/^\/sw\.js$/);
  pedido();
  await a.go(`${a.origin}/`);
  let s = await tarda(`!!document.querySelector('.shell')`, 25);
  ok((s !== null && s < 15) || s, `con sw.js atascado, la app abre (${s} s)`);
  ok(!(await run('!!navigator.serviceWorker.controller')) || 'ya está', 'y sw.js sigue sin llegar');
  ok(await canal(), 'se abre el canal con la foto y el sticker');
  await sleep(1500);
  ok((await run(ADJUNTOS)).length === 0 || (await run(ADJUNTOS)), 'los adjuntos esperan, sin pedir una dirección que fallaría');
  ok(!pedido().some((p) => p.startsWith('/archivo/')), 'nada se pide al servidor de la web');
  await a.shot(`${PARTE}-1-sin-sw`);
  await run(`document.querySelector('.messages button.media').click()`);
  ok(
    await hay(`[...document.querySelectorAll('[role=dialog] img.media')].some((i) => i.src.startsWith('blob:') && i.naturalWidth === 900)`),
    'la foto se ve entera al abrirla, también sin sw.js',
  );
  await a.shot(`${PARTE}-2-visor-sin-sw`);
  await a.key('Escape');
  await hay(`!document.querySelector('[role=dialog] img.media')`);
  suelta();
  ok(await hay(`${ADJUNTOS}.length >= 2 && ${ADJUNTOS}.every(Boolean)`, 20), 'al llegar sw.js, la foto y el sticker salen solos');
  ok(!(await run(`!!document.querySelector('.messages .missing')`)), 'y ninguno se queda roto');
  await a.shot(`${PARTE}-3-con-sw`);
  ok(!pedido().some((p) => p.startsWith('/archivo/')), 'ninguno se pidió al servidor de la web');

  // Recarga forzada: la página nace sin estar a cargo de `sw.js`.
  // Tampoco ahí espera a la descarga, aunque se atasque.
  suelta = atasca(/^\/sw\.js$/);
  await a.send('Page.reload', { ignoreCache: true });
  await sleep(500);
  ok(await hay(`!!document.querySelector('.shell')`, 25), 'tras una recarga forzada, abre');
  await canal();
  ok(await hay(`${ADJUNTOS}.length >= 2 && ${ADJUNTOS}.every(Boolean)`, 25), 'y los adjuntos se ven');
  suelta();

  // ── `sw.js` atascado, con perfil nuevo ──
  suelta = atasca(/^\/sw\.js$/);
  await abre('nuevo');
  await hay(`!!${PORTADA}`, 20);
  await run(`${PORTADA}.click()`);
  s = await tarda(NOMBRE, 25);
  ok((s !== null && s < 15) || s, `con sw.js atascado, quien llega nuevo entra (${s} s)`);
  suelta();
  ok(await hay('!!navigator.serviceWorker.controller', 20), 'y sw.js se pone en marcha al llegar');

  // ── El motor atascado ──
  /** Espera el aviso y lo mira en cada medida. */
  const avisa = async (que, fotos) => {
    ok(await hay(`${RUEDA} && ${AVISO}.join() === 'Preparando friendzz…'`, 5), `${que}: a los 2 s dice que se prepara`);
    await sleep(12_000);
    ok(!(await run(AVISO)).some((t) => TARDA.test(t)), `${que}: a los 14 s aún no avisa`);
    ok(await hay(`!!${REINTENTAR}`, 12), `${que}: a los 20 s deja reintentar`);
    await sleep(1200);
    const textos = await run(AVISO);
    ok((TARDA.test(textos[0]) && textos.length === (movil === undefined ? 1 : 3)) || textos, `${que}: y lo explica`);
    for (const [w, h] of fotos) {
      await pon([w, h]);
      ok(
        await run(`(() => {
          const all = [...document.querySelectorAll('main [role=status] > *')].map((e) => e.getBoundingClientRect());
          const mal = all.filter((r) => r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > innerHeight);
          return (document.documentElement.scrollWidth <= innerWidth && !mal.length) || mal.map((r) => [r.left, r.right, r.bottom]);
        })()`),
        `${que}: cabe a ${w}×${h}`,
      );
      await a.shot(`${PARTE}-aviso-${w}x${h}`);
    }
    await pon(medidas[0]);
  };
  /** Pulsa «Reintentar» y espera a que la página sea otra. */
  const reintenta = async () => {
    await run(`(window.vieja = true, ${REINTENTAR}.click())`);
    return hay(`!window.vieja && document.readyState === 'complete'`, 15);
  };

  suelta = atasca(/\.wasm$/);
  await a.go(`${a.origin}/vacia`);
  await a.go(`${a.origin}/`);
  await avisa('perfil de antes', medidas);
  if (movil === undefined) {
    await a.key('Tab');
    ok(await run(`document.activeElement === ${REINTENTAR}`), 'con el teclado se llega a «Reintentar»');
    await a.shot(`${PARTE}-aviso-foco`);
  }
  ok(await reintenta(), 'reintentar vuelve a empezar');
  ok(await hay(RUEDA, 5), 'y sigue esperando mientras no llega');
  suelta();
  s = await tarda(`!!document.querySelector('.shell')`, 25);
  ok(s !== null && !(await run(FATAL)), `al llegar el motor, abre (${s} s)`);
  ok((await canal()) && (await hay(`${ADJUNTOS}.length >= 2 && ${ADJUNTOS}.every(Boolean)`, 20)), 'con sus mensajes y adjuntos');

  // Sin tocar nada: si llega tarde, abre sola.
  suelta = atasca(/\.wasm$/);
  await a.go(`${a.origin}/vacia`);
  await a.go(`${a.origin}/`);
  ok(await hay(`!!${REINTENTAR}`, 30), 'otra vez atascado, avisa');
  suelta();
  ok(await hay(`!!document.querySelector('.shell')`, 25), 'si llega sin reintentar, abre sola');

  // La descarga se corta a medias: lo dice, y reintentar la termina.
  atasca(/\.wasm$/);
  await a.go(`${a.origin}/vacia`);
  await a.go(`${a.origin}/`);
  await hay(RUEDA, 10);
  await sleep(1500);
  corta();
  ok(await hay(FATAL, 10), 'si la descarga se corta, lo dice');
  ok(await run(`document.querySelector('main').innerText.includes('La descarga no se completó')`), 'y en palabras que se entienden');
  console.log('  cortada:', await run(`document.querySelector('main').innerText.replace(/\\s+/g, ' ')`));
  await a.shot(`${PARTE}-cortada`);
  await run(`[...document.querySelectorAll('main button')].find((b) => b.innerText === 'Reintentar')?.click()`);
  ok(await hay(`!!document.querySelector('.shell')`, 25), 'y reintentar abre');

  // El servidor da un error con el motor, o con el programa que lo lleva.
  for (const [que, re] of [['motor', /\.wasm$/], ['programa', /\/worker-[^/]*\.js$/]]) {
    averia(re);
    await a.go(`${a.origin}/vacia`);
    await a.go(`${a.origin}/`);
    ok(await hay(FATAL, 15), `si el servidor falla con el ${que}, lo dice`);
    // En tableta y teléfono, debajo, va además el detalle técnico para la captura.
    const texto = await run(`document.querySelector('main .hint').innerText.replace(/\\s+/g, ' ')`);
    ok((/La descarga no se completó/.test(texto) && !/failed to fetch|https?:/i.test(texto)) || texto, 'y en palabras que se entienden');
    averia();
    await run(`[...document.querySelectorAll('main button')].find((b) => b.innerText === 'Reintentar')?.click()`);
    ok(await hay(`!!document.querySelector('.shell')`, 25), 'y reintentar abre');
  }

  // Los errores que manda el motor también se leen como frases: con friendzz ya
  // abierto en otra pestaña, y después abre al cerrarla.
  await a.go(`${a.origin}/vacia`);
  await run(`void window.open('/', 'otra')`);
  ok(await hay(`!!window.open('', 'otra').document.querySelector('.shell')`, 30), 'friendzz se abre en otra pestaña');
  await a.go(`${a.origin}/`);
  ok(await hay(FATAL, 25), 'y aquí dice que no puede');
  const ocupado = await run(`document.querySelector('main .hint').innerText`);
  ok(/^No se pudo abrir el almacenamiento .*\)\.$/.test(ocupado) || ocupado, 'con mayúscula y punto');
  await a.shot(`${PARTE}-otra-pestana`);
  await run(`window.open('', 'otra').close()`);
  await sleep(1500);
  await run(`[...document.querySelectorAll('main button')].find((b) => b.innerText === 'Reintentar')?.click()`);
  ok(await hay(`!!document.querySelector('.shell')`, 25), 'cerrada la otra, reintentar abre');

  // Reintentar justo cuando el motor llega y está abriendo el perfil.
  const cuenta = { abre: 0, ocupado: 0 };
  for (const ms of [0, 100, 300, 600, 1000, 1500]) {
    suelta = atasca(/\.wasm$/);
    await a.go(`${a.origin}/vacia`);
    await a.go(`${a.origin}/`);
    await hay(RUEDA, 10);
    await sleep(500);
    suelta();
    await sleep(ms);
    // Lo mismo que hace el botón, sin esperar los 20 s.
    await run(`(sessionStorage.setItem('friendzz.reintento', '1'), location.reload())`).catch(() => {});
    await sleep(700);
    await hay(`!!document.querySelector('.shell') || ${FATAL}`, 25);
    const fatal = await run(FATAL);
    cuenta[fatal ? 'ocupado' : 'abre']++;
    if (fatal) {
      await a.shot(`${PARTE}-ocupado-${ms}`);
      await a.send('Page.reload');
      await sleep(700);
    }
    ok(await hay(`!!document.querySelector('.shell')`, 25), `reintentar ${ms} ms después de llegar el motor acaba abriendo`);
  }
  console.log('  reintentar a mitad de abrir:', JSON.stringify(cuenta));
  ok(cuenta.ocupado === 0 || cuenta, 'y a la primera, sin «No se pudo iniciar»');

  // Perfil nuevo: tras reintentar no vuelve a la portada.
  suelta = atasca(/\.wasm$/);
  await abre('nueva2');
  await hay(`!!${PORTADA}`, 20);
  await run(`${PORTADA}.click()`);
  ok(await hay(`${AVISO}.includes('La primera vez tarda un poco más.')`, 10), 'a quien llega nuevo le dice que la primera vez tarda más');
  ok(await hay(`!!${REINTENTAR}`, 25), 'y también puede reintentar');
  ok(await reintenta(), 'reintenta');
  ok(await hay(RUEDA, 5), 'y sigue en la espera, no en la portada');
  suelta();
  ok(await hay(NOMBRE, 25), 'al llegar el motor, entra');

  // Nada se ha perdido ni duplicado.
  const luego = await resumen();
  ok(antes === luego || [antes, luego], 'el perfil de antes sigue igual');
});
