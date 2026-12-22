// Los dos recorridos de teléfono, con el tamaño, el idioma y la letra que pida
// cada archivo. Es Chrome con un dedo simulado: no sustituye a un teléfono, y
// el teclado se imita encogiendo lo que la página cree que se ve.
import { spawnSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { ok, recorrido, salida, sleep } from './recorrido.mjs';

const IDIOMAS = { es: 'es-ES', en: 'en-US', fr: 'fr-FR', de: 'de-DE', pt: 'pt-BR', it: 'it-IT' };
const ANDROID =
  'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36';

/** Un selector de CSS o una expresión entre paréntesis, como en `tap`. */
const find = (sel) => (sel.startsWith('(') ? sel : `document.querySelector(${JSON.stringify(sel)})`);
/** La fila de una lista que lleva ese texto. */
const row = (text, list) =>
  `([...document.querySelectorAll('${list}')].find((b) => b.innerText.includes(${JSON.stringify(text)})))`;

// Corre en la página: lo que se sale a lo ancho, lo que cuesta acertar con el
// dedo (menos de 44 px, contando la zona ampliada) y los textos recortados.
const MEDIR = `(() => {
  const out = [];
  const W = innerWidth;
  if (document.documentElement.scrollWidth > W) out.push('la página se desplaza a lo ancho');
  const clip = (e) => {
    for (let p = e.parentElement; p; p = p.parentElement)
      if (/auto|scroll|hidden/.test(getComputedStyle(p).overflowX)) return p;
    return null;
  };
  for (const e of document.querySelectorAll('button,a,input,textarea,[role=tab]')) {
    const b = e.getBoundingClientRect();
    if (!b.width || !b.height || e.closest('[inert]') || e.type === 'file') continue;
    if (getComputedStyle(e).visibility === 'hidden') continue;
    const id = (e.ariaLabel || e.innerText || e.placeholder || e.className).trim().slice(0, 30);
    const c = clip(e);
    const slides = c && /auto|scroll/.test(getComputedStyle(c).overflowX) && c.scrollWidth > c.clientWidth + 1;
    if (!slides && (b.left < -1 || b.right > W + 1)) out.push('fuera: ' + id);
    const after = getComputedStyle(e, '::after');
    const grown = after.content !== 'none' && after.position === 'absolute';
    const extra = grown ? -2 * Math.min(0, parseFloat(after.top) || 0) : 0;
    const box = e.closest('label')?.getBoundingClientRect() ?? b;
    const low = Math.max(b.height, box.height) + extra < 43.5;
    if (low && !e.closest('.text') && !e.matches('input,textarea'))
      out.push('bajo ' + Math.round(b.height) + ': ' + id);
    if (e.matches('button') && Math.max(b.width, box.width) + extra < 43.5)
      out.push('estrecho ' + Math.round(b.width) + ': ' + id);
  }
  for (const e of document.querySelectorAll('button,.phone-tabs .label')) {
    if (!e.offsetWidth || e.closest('[inert]') || !e.innerText.trim()) continue;
    // La zona de toque ampliada y el lápiz de la foto sobresalen a propósito.
    const grown = getComputedStyle(e, '::after').position === 'absolute' || e.matches('.photo');
    if (!grown && e.scrollHeight > e.clientHeight + 3 && !/auto|scroll/.test(getComputedStyle(e).overflowY))
      out.push('texto cortado: ' + e.innerText.trim().slice(0, 30));
    if (e.matches('.label') && e.scrollWidth > e.clientWidth + 1) out.push('nombre cortado: ' + e.innerText);
  }
  return [...new Set(out)];
})()`;

/** Convierte la pestaña en un teléfono de ese tamaño. */
export async function telefono(a, W, H, lang, letra) {
  const { run, hay } = a;
  await a.send('Emulation.setUserAgentOverride', { userAgent: ANDROID, acceptLanguage: IDIOMAS[lang] });
  if (lang !== 'es')
    await a.send('Page.addScriptToEvaluateOnNewDocument', {
      source: `try { localStorage.setItem('friendzz.idioma', '${lang}') } catch {}`,
    });
  // La letra del sistema no se puede simular: se fija la medida que toma la app.
  if (letra)
    await a.send('Page.addScriptToEvaluateOnNewDocument', {
      source: `setInterval(() => document.documentElement?.style.setProperty('--letter', '${letra}'), 200)`,
    });
  const pantalla = async (width, height) => {
    await a.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
    await a.send('Emulation.setDeviceMetricsOverride', {
      width,
      height,
      screenWidth: width,
      screenHeight: height,
      deviceScaleFactor: 2,
      mobile: true,
    });
    await sleep(350);
  };
  await pantalla(W, H);
  return {
    pantalla,
    en: (name) => hay(`document.documentElement.dataset.screen === ${JSON.stringify(name)}`, 12),
    foto: async (name) => {
      await sleep(350);
      await a.shot(name);
    },
    atras: async () => {
      await run('history.back()');
      await sleep(700);
    },
    mide: async (name) => {
      const r = await run(MEDIR);
      ok(r.length === 0 || r, `${name}: nada se sale y todo se acierta con el dedo`);
    },
    teclado: async (open) => {
      const k = open ? Math.round(H * (H > W ? 0.42 : 0.52)) : 0;
      await run(`(() => {
        const v = visualViewport;
        if (${k}) Object.defineProperty(v, 'height', { configurable: true, get: () => innerHeight - ${k} });
        else delete v.height;
        v.dispatchEvent(new Event('resize'));
      })()`);
      await sleep(300);
    },
    /** Se ve entero, sin que lo tape el teclado. */
    visto: (sel) =>
      run(`(() => {
        const e = ${find(sel)};
        const r = e?.getBoundingClientRect();
        if (!r) return 'no está';
        if (!r.width) return 'no se ve';
        const v = visualViewport;
        const over = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        if (over && !e.contains(over) && !over.contains(e)) return 'lo tapa ' + (over.className || over.tagName);
        return (r.top >= v.offsetTop - 1 && r.bottom <= v.offsetTop + v.height + 1) || [r.top, r.bottom, v.height];
      })()`),
    /** Toca algo que puede quedar más abajo: antes se desliza hasta verlo. */
    busca: async (sel) => {
      await run(`${find(sel)}.scrollIntoView({ block: 'center' })`);
      await sleep(300);
      await a.tap(sel);
    },
  };
}

const CUADRO = `!!document.querySelector('dialog[open]:not([inert])')`;
const CANAL = '.sidebar .channels .row:not(.create)';

/** Alguien nuevo: portada, alta, primer servidor y primer chat, con teclado. */
const estreno = (W, H, { lang = 'es', letra } = {}) =>
  recorrido(async ({ a }) => {
    const { run, tap, hay, type } = a;
    const { pantalla, en, foto, atras, mide, teclado, visto } = await telefono(a, W, H, lang, letra);
    const screen = (name) => run(`document.documentElement.dataset.screen === '${name}'`);

    await a.go(`http://estreno.localhost:${a.port}/`);
    ok(await hay(`!!document.querySelector('main .first h1')`), 'portada');
    await sleep(900);
    ok((await run(`document.documentElement.dataset.tablet`)) === 'phone', 'se reconoce como teléfono');
    ok(await visto('nav .btn.primary'), 'entrar está a la vista');
    await mide('portada');
    await foto('1-portada');
    await run(`document.querySelector('main').scrollTo(0, 99999)`);
    await foto('1-portada-fin');
    await run(`document.querySelector('main').scrollTo(0, 0)`);

    await tap('nav .btn.primary');
    ok(await hay(`!!document.querySelector('#name')`, 30), 'la portada lleva al alta');
    await sleep(500);
    await mide('alta');
    await foto('2-alta');
    await tap('#name');
    await teclado(true);
    await type('Marta');
    await sleep(200);
    ok(await visto('#name'), 'alta con teclado: el campo se ve');
    ok(await visto('button[type=submit]'), 'alta con teclado: el botón se ve');
    await foto('2-alta-teclado');
    ok(
      await run(`parseFloat(getComputedStyle(document.querySelector('#name')).fontSize) >= 16`),
      'el campo no provoca la ampliación de iOS',
    );
    await tap('button[type=submit]');
    await teclado(false);
    ok(await hay(`!!document.querySelector('.phone-tabs')`), 'el alta lleva a Inicio');
    ok(await en('home'), 'pantalla de Inicio');
    await sleep(600);
    await mide('inicio');
    await foto('3-inicio');
    ok(
      await run(
        `['.rail', '.sidebar'].every((s) => getComputedStyle(document.querySelector(s)).display === 'none')`,
      ),
      'una sola cosa en pantalla',
    );

    await tap('.phone-tabs button:nth-child(2)');
    ok(await en('messages'), 'barra: Mensajes');
    await mide('mensajes');
    await foto('3-mensajes');
    await tap('.phone-tabs button:nth-child(3)');
    ok(await en('servers'), 'barra: Servidores');
    await mide('servidores');
    await foto('4-servidores-vacio');
    await tap('.rail .list .quiet');
    ok(await hay(CUADRO), 'añadir servidor');
    await mide('añadir servidor');
    await foto('4-anadir-servidor');
    await atras();
    ok(!(await run(CUADRO)) && (await screen('servers')), 'atrás cierra el cuadro y no sale de la pantalla');
    await tap('.rail .list .quiet');
    await sleep(500);
    if (!(await a.at('#server-name'))) await tap(`(document.querySelector('dialog[open] [role=tab]'))`);
    await tap('dialog[open] #server-name');
    await teclado(true);
    await type('Senderismo');
    await sleep(200);
    ok(await visto('dialog[open] #server-name'), 'cuadro con teclado: el campo se ve');
    await foto('4-crear-servidor-teclado');
    ok(await visto('dialog[open] form [type=submit]'), 'cuadro con teclado: el botón se ve');
    await run(`document.querySelector('dialog[open] form').requestSubmit()`);
    await teclado(false);
    ok(await en('channels'), 'crear un servidor lleva a sus canales');
    await sleep(900);
    await mide('canales');
    await foto('5-canales');
    ok(await run(`!document.querySelector('.chat')`), 'la lista no abre ningún canal a escondidas');

    await tap(CANAL);
    ok(await en('chat'), 'un canal abre el chat');
    await sleep(800);
    await mide('chat');
    await foto('6-chat-vacio');
    await tap('.composer textarea');
    await teclado(true);
    const dice = async (text) => {
      await type(text);
      await sleep(120);
      await tap('.composer .send');
      await sleep(350);
    };
    await dice('¿Vamos el sábado?');
    ok(await run(`document.activeElement?.tagName === 'TEXTAREA'`), 'enviar no cierra el teclado');
    await dice('Podemos salir a las nueve y comer arriba. He mirado el tiempo y da sol toda la mañana.');
    await dice('Yo llevo el café ☕');
    await type('Una línea');
    await a.key('Enter');
    await type('y otra');
    ok(await run(`document.querySelector('.composer textarea').value.includes('\\n')`), 'Intro baja de línea');
    ok(await visto('.composer'), 'chat con teclado: la barra se ve');
    ok(
      await visto(`([...document.querySelectorAll('.msg')].at(-1))`),
      'chat con teclado: el último mensaje se ve',
    );
    await mide('chat con teclado');
    await foto('6-chat-teclado');
    await run('document.activeElement.blur()');
    await teclado(false);
    await foto('6-chat');

    await a.hold(`([...document.querySelectorAll('.msg .bubble')].at(-2))`);
    ok(await run(`!!document.querySelector('.menu.placed')`), 'mantener pulsado abre el menú del mensaje');
    ok(
      await run(`/Podemos salir/.test(document.querySelector('.menu .about')?.innerText ?? '')`),
      'y dice de qué mensaje es',
    );
    await mide('menú de mensaje');
    await foto('7-menu-mensaje');
    await atras();
    const solo = async () =>
      (await run(`!document.querySelector('.menu:not([inert])')`)) && (await screen('chat'));
    ok(await solo(), 'atrás cierra el menú y sigue en el chat');
    await tap('.compose .extra');
    await sleep(200);
    await mide('menú de añadir');
    await foto('7-menu-anadir');
    await tap([W / 2, 20]);
    await sleep(500);
    ok(await solo(), 'tocar fuera solo cierra el menú');
    await tap('.composer .emoji');
    await sleep(500);
    await foto('7-emojis');
    await atras();
    ok(await run(`!document.querySelector('.picker:not([inert])')`), 'atrás cierra los emojis');
    await tap('.chat header .search .icon-btn');
    await sleep(300);
    await type('sábado');
    await sleep(900);
    await mide('buscar');
    await foto('7-buscar');
    await tap('.chat header .find .icon-btn');

    // El borrador se guarda un momento después de escribir.
    await sleep(1500);
    await a.send('Page.reload');
    ok(
      await hay(
        `document.documentElement.dataset.screen === 'chat' && !!document.querySelector('.composer textarea')`,
        30,
      ),
      'recargar vuelve al mismo chat',
    );
    ok(
      await hay(`document.querySelector('.composer textarea').value.includes('y otra')`, 8),
      'y conserva lo que se estaba escribiendo',
    );
    await atras();
    ok(await en('channels'), 'atrás: del chat a los canales');
    await atras();
    ok(await en('servers'), 'atrás: de los canales a Servidores');
    await sleep(400);
    await mide('servidores con uno');
    await foto('4-servidores');
    await tap('.rail .list .row');
    await en('channels');
    await tap(CANAL);
    await en('chat');
    await sleep(300);
    await tap('.phone-back');
    ok(await en('channels'), 'el botón de volver hace lo mismo');
    await sleep(500);
    await tap('.phone-back');
    ok(await en('servers'), 'y otra vez');
    await tap('.phone-tabs button:nth-child(1)');
    await en('home');
    await tap('.phone-tabs button:nth-child(4)');
    await sleep(600);
    await foto('8-ajustes');
    await mide('lista de ajustes');
    await atras();
    ok(!(await run(CUADRO)), 'atrás cierra Ajustes');

    const red = (offline) =>
      a.send('Network.emulateNetworkConditions', {
        offline,
        latency: 0,
        downloadThroughput: offline ? 0 : -1,
        uploadThroughput: offline ? 0 : -1,
      });
    await a.send('Network.enable');
    await red(true);
    ok(await hay(`!!document.querySelector('.note.warn')`, 5), 'sin conexión: lo dice');
    await foto('9-sin-conexion');
    await red(false);
    await sleep(400);

    await pantalla(H, W);
    ok(
      (await run(`document.documentElement.dataset.tablet`)) === 'phone',
      'girado sigue siendo un teléfono',
    );
    await a.raton(W, H);
    ok(
      await hay(
        `document.documentElement.dataset.tablet === undefined && !document.querySelector('.phone-tabs')`,
        5,
      ),
      'con ratón, una ventana estrecha es escritorio',
    );
  });

/** Ana, con sus chats de antes, y Leo escribiéndole. */
const compania = (W, H) =>
  recorrido(async ({ a, leo, T }) => {
    const { run, tap, hay } = a;
    const { en, foto, atras, busca } = await telefono(a, W, H, 'es');
    const CANALES = '.sidebar .channels .row';
    const SERVIDORES = '.rail .list .row';
    const otro = (await leo.call('channels', { server: T.chat })).find((c) => c.name === 'otro').id;
    const prueba = async () => {
      await tap('.phone-tabs button:nth-child(3)');
      await en('servers');
      await busca(row('Prueba', SERVIDORES));
      return en('channels');
    };

    await a.load();
    ok(await en('home'), 'Ana abre en Inicio');
    await foto('inicio');
    ok(await prueba(), 'servidor: lista de canales');
    const general = await run(`${row('general', CANALES)}.innerText`);
    ok(/\d/.test(general) || general, 'entrar en el servidor no marca el canal como leído');
    await leo.call('sendMessage', { chat: T.chat, channel: otro, text: '¿Quién trae la cámara?' });
    ok(
      await hay(`/\\d/.test(${row('otro', CANALES)}?.innerText ?? '')`, 30),
      'llega un mensaje: el canal lo cuenta',
    );
    await foto('canales');
    await atras();
    ok(await hay(`!!document.querySelector('.phone-tabs button:nth-child(3) .badge')`), 'y la barra también');

    await tap('.phone-tabs button:nth-child(1)');
    await en('home');
    ok(await hay(`!!${row('cámara', '.home .row')}`), 'Inicio: por leer');
    await foto('por-leer');
    await busca(row('cámara', '.home .row'));
    ok(await en('chat'), 'Inicio abre un chat');
    await sleep(700);
    ok(
      await run(`/otro/.test(document.querySelector('.chat header h1').innerText)`),
      'el que toca, sin pasar por otro',
    );
    await atras();
    ok(await en('home'), 'y atrás vuelve a Inicio');

    await prueba();
    await busca(row('general', CANALES));
    await en('chat');
    await sleep(900);
    await foto('chat');
    await a.hold(`([...document.querySelectorAll('.msg:not(.mine) .bubble')].at(-1))`);
    await busca(row('conversación', '.menu .items button'));
    await sleep(700);
    ok(
      await run(`document.querySelector('.thread-panel')?.getBoundingClientRect().width >= innerWidth - 2`),
      'la conversación ocupa el ancho',
    );
    ok(
      (await run(`[...document.querySelectorAll('.composer')].filter((e) => e.offsetWidth).length`)) === 1,
      'y hay un solo campo donde escribir',
    );
    await foto('conversacion');
    await atras();
    ok(
      await run(`!document.querySelector('.thread-panel') && !!document.querySelector('.chat')`),
      'atrás la cierra y sigue en el chat',
    );
    await tap(`([...document.querySelectorAll('.chat header [role=tab]')].at(-1))`);
    await sleep(900);
    await foto('tablero');
    await tap('.chat header [role=tab]');
    await sleep(400);

    // El sistema deja la pestaña parada un minuto y se vuelve a ella.
    await run(`(() => {
      const now = Date.now;
      let state = 'hidden';
      Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => state });
      document.dispatchEvent(new Event('visibilitychange'));
      Date.now = () => now() + 60000;
      state = 'visible';
      document.dispatchEvent(new Event('visibilitychange'));
      Date.now = now;
      delete document.visibilityState;
    })()`);
    ok(await hay(`!!document.querySelector('.note')`, 3), 'al volver de una pausa lo dice');
    await foto('pausa');
    await atras();
    await atras();
    ok(await en('servers'), 'atrás dos veces: Servidores');
  });

/** Lo que se repite al entrar en el servidor «Prueba» y en su canal. */
export const camino = ({ a }, { en, busca }) => {
  const canales = async () => {
    await a.load();
    // Al recargar se vuelve a donde se estaba: dentro de un servidor no hay barra, hay «Volver».
    for (let i = 0; i < 2; i++) {
      await a.hay(`!!document.querySelector('.phone-tabs, .phone-back')`, 20);
      if (!(await a.run(`!!document.querySelector('.phone-back')`))) break;
      await a.tap('.phone-back');
      await sleep(600);
    }
    await a.tap('.phone-tabs button:nth-child(3)');
    await en('servers');
    await busca(row('Prueba', '.rail .list .row'));
    return en('channels');
  };
  return {
    canales,
    general: async () => {
      await canales();
      await busca(row('general', '.sidebar .channels .row'));
      await en('chat');
      const t0 = Date.now();
      const listo = await a.hay(`!!document.querySelector('.chat .scroller') && !document.querySelector('.chat .scroller > .skeleton')`, 20);
      ok(listo, 'el canal termina de cargar');
      if (Date.now() - t0 > 1000) console.log(`  nota: el canal tardó ${Date.now() - t0} ms en cargar`);
      await sleep(900);
    },
  };
};
/** Todo lo de un cuadro o de una página, en dos capturas: arriba y al final. */
const entero = ({ run }, { foto, mide }) => async (name, box) => {
  await sleep(300);
  await mide(name);
  await foto(name);
  const more = await run(`(() => {
    const e = document.querySelector(${JSON.stringify(box)});
    if (!e || e.scrollHeight < e.clientHeight + 40) return false;
    e.scrollTo(0, 99999);
    return true;
  })()`);
  if (!more) return;
  await mide(`${name}, al final`);
  await foto(`${name}-fin`);
  await run(`document.querySelector(${JSON.stringify(box)}).scrollTo(0, 0)`);
};

/** Mensajes directos, Ajustes, los de un servidor, menús y cuadros. */
const ajustes = (W, H, { letra } = {}) =>
  recorrido(async (todo) => {
    const { a, leo } = todo;
    const { run, tap, hay } = a;
    const tel = await telefono(a, W, H, 'es', letra);
    const { en, foto, atras, busca, mide, teclado } = tel;
    const { canales } = camino(todo, tel);
    const ver = entero(a, tel);
    const DLG = 'dialog[open]:not([inert])';
    const titulo = () => run(`document.querySelector('${DLG} h2')?.innerText`);

    await a.load();
    // Mensajes directos, con uno de Leo.
    const ana = (await leo.call('contacts'))[0];
    await leo.call('sendMessage', { chat: ana.chat, text: '¿Te llevo en coche el sábado?' });
    await tap('.phone-tabs button:nth-child(2)');
    ok(await hay(`!!${row('Leo', '.sidebar .contacts .row')}?.querySelector('.count')`, 40), 'directos: por leer');
    await mide('directos');
    await foto('directos');
    await tap(row('Leo', '.sidebar .contacts .row'));
    ok(await en('chat'), 'un directo abre su chat');
    await sleep(800);
    await mide('chat directo');
    await foto('chat-directo');
    await atras();
    ok(await en('messages'), 'atrás: vuelve a Mensajes');
    await tap(row('Notas privadas', '.sidebar .row'));
    await en('chat');
    await sleep(500);
    await foto('notas');
    await atras();
    await tap('.sidebar > header .icon-btn');
    await ver('anadir-contacto', DLG);
    await atras();

    // Ajustes: la lista y, dentro, una sección cada vez.
    await tap('.phone-tabs button:nth-child(4)');
    await sleep(500);
    ok(await run(`!!document.querySelector('.layout[data-step=list]')`), 'Ajustes empieza por la lista');
    await ver('ajustes', DLG);
    const n = await run(`document.querySelectorAll('${DLG} .nav button').length`);
    for (let i = 1; i <= n; i++) {
      const name = await run(`document.querySelector('${DLG} .nav button:nth-child(${i})').innerText.trim()`);
      await busca(`${DLG} .nav button:nth-child(${i})`);
      await sleep(500);
      ok((await titulo()) === name, `ajustes: dentro de «${name}»`);
      await ver(`ajustes-${i}`, DLG);
      if (i === n) {
        // Las licencias están un paso más adentro: atrás sale de una en una.
        await busca(`([...document.querySelectorAll('${DLG} .project')].at(-1))`);
        ok(await hay(`!document.querySelector('${DLG} .project')`, 5), 'se abren las licencias');
        await ver('licencias', DLG);
        await atras();
        ok(await run(`!!document.querySelector('${DLG} .layout[data-step=section] .project')`), 'atrás: de las licencias a la sección');
      }
      await atras();
      ok(
        await run(`!!document.querySelector('${DLG} .layout[data-step=list]')`),
        `atrás: de «${name}» a la lista`,
      );
    }
    await busca(`${DLG} .nav button:nth-child(1)`);
    await busca(`${DLG} #my-phrase`);
    await teclado(true);
    await a.type('De ruta');
    await sleep(300);
    ok(await tel.visto(`${DLG} #my-phrase`), 'perfil con teclado: el campo se ve');
    ok(await tel.visto(`${DLG} .bar .primary`), 'perfil con teclado: «Guardar» se ve');
    await foto('perfil-teclado');
    await tap(`${DLG} .bar .primary`);
    await teclado(false);
    ok(await hay(`!document.querySelector('${DLG} .bar')`, 5), 'y se guarda');
    await tap(`${DLG} header .icon-btn:last-child`);
    await sleep(700);
    ok(await run(`!document.querySelector('${DLG}')`), 'cerrar desde una sección cierra Ajustes');

    // Los de un servidor.
    await canales();
    await tap('.sidebar > header .icon-btn');
    await ver('servidor', DLG);
    const m = await run(`document.querySelectorAll('${DLG} .nav button').length`);
    for (let i = 1; i <= m; i++) {
      await busca(`${DLG} .nav button:nth-child(${i})`);
      await ver(`servidor-${i}`, DLG);
      await atras();
    }
    await busca(row('Miembros', `${DLG} .nav button`));
    const abrir = `([...document.querySelectorAll('${DLG} .people li button.icon-btn, ${DLG} .people li .small')].at(-1))`;
    if (await a.at(abrir)) {
      await busca(abrir);
      await ver('servidor-miembro', DLG);
    }
    await atras();
    await atras();
    ok(await run(`!document.querySelector('${DLG}')`), 'atrás dos veces: fuera de los ajustes');
    await tap('.sidebar > header .icon-btn:last-child');
    await sleep(900);
    await ver('invitar', DLG);
    await atras();
    await tap('.sidebar .tabs [role=tab]:nth-child(2)');
    await sleep(300);
    await tap(row('Leo', '.sidebar .members .row'));
    await mide('miembros');
    await foto('miembros');
    await tap('.sidebar .tabs [role=tab]:nth-child(1)');
    await tap('.sidebar .create');
    await ver('crear-canal', DLG);
    await tap(`${DLG} #channel-name`);
    await teclado(true);
    await a.type('fotos');
    await sleep(200);
    ok(await tel.visto(`${DLG} #channel-name`), 'crear canal con teclado: el campo se ve');
    await foto('crear-canal-teclado');
    await teclado(false);
    await busca(`${DLG} [type=submit]`);
    await ver('crear-canal-2', DLG);
    await busca(`${DLG} [type=submit]`);
    ok(await en('chat'), 'crear un canal lo abre');
    await sleep(600);
    await tap('.compose .extra');
    await tap(row('Encuesta', '.menu button'));
    await ver('encuesta', DLG);
    await atras();
    await sleep(400);
    await foto('encuesta-cerrada');
    await tap('.phone-back');
    await en('channels');
    await tap('.phone-back');
    await en('servers');
    await a.hold(row('Senderismo', '.rail .list .row'));
    await mide('menú de servidor');
    await foto('menu-servidor');
  });

/** Fotos, visor, archivos, audios, stickers y GIF. */
const fotos = (W, H) =>
  recorrido(async (todo) => {
    const { a, leo, T, permiso } = todo;
    const { run, tap, hay } = a;
    const tel = await telefono(a, W, H, 'es');
    const { foto, atras, mide, busca } = tel;
    const { general } = camino(todo, tel);
    // Leo manda dos fotos seguidas, una alta y un archivo con nombre largo.
    const enviar = (name, mime, w, h, body) =>
      leo.run(`(async () => {
        const w = ${w}, h = ${h};
        const blob = await (async () => { ${body} })();
        const bytes = new Uint8Array(await blob.arrayBuffer());
        const thumb = w ? await (async () => {
          const small = new OffscreenCanvas(480, Math.round((480 * h) / w));
          small.getContext('2d').drawImage(await createImageBitmap(blob), 0, 0, small.width, small.height);
          const b = new Uint8Array(await (await small.convertToBlob({ type: 'image/jpeg', quality: 0.7 })).arrayBuffer());
          return btoa(String.fromCharCode(...b));
        })() : undefined;
        const upload = JSON.parse(await order('uploadBegin', {}));
        for (let i = 0; i < bytes.length; i += 30000)
          await order('uploadAppend', { upload, data: btoa(String.fromCharCode(...bytes.subarray(i, i + 30000))) });
        await order('sendFile', { ...${JSON.stringify(T)}, text: '', upload, name: '${name}', mime: '${mime}', width: w || undefined, height: h || undefined, thumb });
      })()`);
    const PAISAJE = `
      const c = new OffscreenCanvas(w, h), g = c.getContext('2d');
      const s = g.createLinearGradient(0, 0, 0, h);
      s.addColorStop(0, '#7fb2d6'); s.addColorStop(1, '#f3dcb8');
      g.fillStyle = s; g.fillRect(0, 0, w, h);
      g.fillStyle = '#4d6b52'; g.beginPath(); g.moveTo(0, h);
      g.lineTo(w * 0.3, h * 0.4); g.lineTo(w * 0.55, h * 0.7); g.lineTo(w * 0.75, h * 0.35); g.lineTo(w, h); g.fill();
      return c.convertToBlob({ type: 'image/png' });`;
    const TONO = `
      const n = 8000 * 12, b = new DataView(new ArrayBuffer(44 + n * 2));
      const t = (o, s) => [...s].forEach((c, i) => b.setUint8(o + i, c.charCodeAt(0)));
      t(0, 'RIFF'); b.setUint32(4, 36 + n * 2, true); t(8, 'WAVEfmt '); b.setUint32(16, 16, true);
      b.setUint16(20, 1, true); b.setUint16(22, 1, true); b.setUint32(24, 8000, true); b.setUint32(28, 16000, true);
      b.setUint16(32, 2, true); b.setUint16(34, 16, true); t(36, 'data'); b.setUint32(40, n * 2, true);
      for (let i = 0; i < n; i++) b.setInt16(44 + i * 2, Math.sin(i / 6) * 9000 * Math.abs(Math.sin(i / 3000)), true);
      return new Blob([b], { type: 'audio/wav' });`;
    await enviar('cumbre.png', 'image/png', 1200, 800, PAISAJE);
    await enviar('sendero.png', 'image/png', 800, 1200, PAISAJE);
    await leo.call('sendMessage', { ...T, text: 'Así estaba la cumbre' });
    await enviar('refugio.png', 'image/png', 1600, 700, PAISAJE);
    await enviar('Itinerario completo del fin de semana con horarios.pdf', 'application/pdf', 0, 0, `return new Blob(['x'.repeat(90000)])`);
    await enviar('grabacion-del-rio.wav', 'audio/wav', 0, 0, TONO);
    await general();
    ok(await hay(`document.querySelectorAll('.msg').length >= 5 && !!document.querySelector('.msg .audio')`, 60), 'llegan las fotos, el archivo y el audio');
    await sleep(3000);
    await mide('chat con archivos');
    await foto('chat-archivos');
    await run(`document.querySelector('.bubble.photo')?.scrollIntoView({ block: 'start' })`);
    await sleep(600);
    await mide('chat con fotos');
    await foto('chat-fotos');
    const FOTO = `([...document.querySelectorAll('.bubble.photo button:not(.tools button, .chip)')].filter((b) => b.offsetWidth > 60).at(-1))`;
    // Quien acaba de llegar no manda fotos que se vean solas: se tocan, llegan y se abren.
    if (!(await run(`!!document.querySelector('.bubble.photo img')`))) {
      for (const n of [-1, -2, -3]) {
        await busca(FOTO.replace('at(-1)', `at(${n})`));
        if (await hay(`!!document.querySelector('.viewer img.media:not(.pending)')`, 10)) await atras();
        await sleep(400);
      }
      ok(await hay(`document.querySelectorAll('.bubble.photo img').length >= 3`, 20), 'tocar una foto la descarga');
      await foto('chat-fotos-2');
    }
    await busca(FOTO);
    ok(await hay(`!!document.querySelector('.viewer img.media:not(.pending)')`, 10), 'tocar una foto la abre');
    await mide('visor');
    await foto('visor');
    const nombre = () => run(`document.querySelector('.viewer .name')?.innerText`);
    const antes = await nombre();
    await a.swipe(W * 0.3, H * 0.5, W * 0.75, H * 0.5);
    await sleep(700);
    ok((await nombre()) !== antes, 'deslizar pasa a la anterior');
    await foto('visor-otra');
    await atras();
    ok(await run(`!document.querySelector('.viewer:not([inert])') && !!document.querySelector('.chat')`), 'atrás cierra la foto');
    await a.hold(FOTO);
    await mide('menú de una foto');
    await foto('menu-foto');
    await atras();

    // Escuchar y grabar.
    await busca('.msg .audio .play');
    ok(await hay(`!!document.querySelector('.msg .audio .bar.past') || /\\//.test(document.querySelector('.msg .audio .time')?.innerText ?? '')`, 12), 'el audio suena');
    await foto('audio-sonando');
    await tap('.msg .audio .play');
    await permiso('microphone');
    const MIC = `([...document.querySelectorAll('.composer button')].find((b) => /[Gg]rabar/.test(b.title + b.ariaLabel) && b.offsetWidth))`;
    await tap(MIC);
    ok(await hay(`!!document.querySelector('.recorder .time')`, 10), 'grabar un audio');
    await sleep(2500);
    await mide('grabando');
    await foto('grabando');
    ok(await tel.visto('.recorder .send'), 'el botón de enviar el audio se ve');
    await tap('.recorder .send');
    ok(await hay(`!document.querySelector('.recorder') && !!document.querySelector('.msg.mine .audio')`, 15), 'y enviarlo');
    await foto('audio-enviado');

    // Elegir fotos propias antes de enviarlas.
    await run(`(async () => {
      const w = 900, h = 600;
      const blob = await (async () => { ${PAISAJE} })();
      const d = new DataTransfer();
      for (const n of ['uno.png', 'dos.png', 'tres.png']) d.items.add(new File([blob], n, { type: 'image/png' }));
      const i = [...document.querySelectorAll('.chat input[type=file]')][0];
      i.files = d.files;
      i.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await sleep(900);
    await mide('fotos por enviar');
    await foto('por-enviar');
    await tap('.composer .send');
    ok(await hay(`document.querySelectorAll('.msg.mine .bubble.photo img, .mine .photo .tile').length >= 3`, 20), 'enviar tres a la vez');
    await sleep(900);
    await foto('album');

    for (const [name, re] of [['emojis', '^Emoji'], ['stickers', '^Sticker'], ['gifs', '^GIF']]) {
      if (!(await run(`!!document.querySelector('.picker:not([inert])')`))) await tap('.composer .emoji');
      await sleep(500);
      const tab = `([...document.querySelectorAll('.picker .tabs button')].find((b) => /${re}/i.test(b.innerText)))`;
      if (await a.at(tab)) await tap(tab);
      await sleep(500);
      await mide(name);
      await foto(name);
    }
    await atras();
    const MULTI = `([...document.querySelectorAll('.chat header [role=tab]')].find((b) => /Multimedia/.test(b.innerText + b.title)))`;
    if (await a.at(MULTI)) {
      await busca(MULTI);
      await sleep(900);
      await mide('multimedia');
      await foto('multimedia');
    }
  });

/** Voz y vídeo con Leo, que está en una computadora. */
const llamada = (W, H) =>
  recorrido(async (todo) => {
    const { a, leo, T, permiso } = todo;
    const { run, tap, hay } = a;
    const tel = await telefono(a, W, H, 'es');
    const { en, foto, atras, mide, busca } = tel;
    const { canales } = camino(todo, tel);
    await permiso('microphone');
    await permiso('camera');
    const voz = (await leo.call('channels', { server: T.chat })).find((c) => c.name === 'voz').id;
    await leo.call('voiceJoin', { server: T.chat, channel: voz }).catch((e) => console.log('  Leo no entra:', e.message));
    await canales();
    await sleep(1500);
    await busca(row('voz', '.sidebar .channels .row'));
    ok(await hay(`!!document.querySelector('.sidebar .call .leave')`, 15), 'entrar en la llamada');
    await sleep(1500);
    await mide('llamada');
    await foto('llamada');
    await tap('.sidebar .call .unable');
    ok(await hay(`/no se puede compartir/.test(document.querySelector('.toast')?.innerText ?? '')`, 3), 'compartir pantalla: dice por qué no');
    await foto('llamada-pantalla');
    await tap(a.boton('/Silenciar micrófono/'));
    ok(await hay(`!!document.querySelector('.sidebar .call .off')`, 5), 'silenciarse');
    await tap(a.boton('/Encender la cámara/'));
    ok(await hay(`!!document.querySelector('.with-video')`, 12), 'encender la cámara');
    await sleep(1500);
    await foto('camara-canales');
    await busca(row('general', '.sidebar .channels .row'));
    await en('chat');
    await sleep(1500);
    await mide('vídeo y chat');
    await foto('video-chat');
    const AMPLIAR = a.boton('/Ampliar el vídeo/');
    if (await a.at(AMPLIAR)) {
      await tap(AMPLIAR);
      await sleep(600);
      await mide('vídeo ampliado');
      await foto('video-grande');
      await atras();
      await sleep(400);
      await foto('video-grande-atras');
    }
    while (!(await run(`document.documentElement.dataset.screen === 'channels'`))) {
      await atras();
      if (await run(`document.documentElement.dataset.screen === 'servers'`)) break;
    }
    await tap(a.boton('/Salir del canal de voz/'));
    ok(await hay(`![...document.querySelectorAll('button')].some((b) => /Salir del canal de voz/.test(b.title + b.ariaLabel))`, 5), 'colgar');
  });

/** Tablero, calendario, tareas y wiki. */
const paginas = (W, H, { letra } = {}) =>
  recorrido(async (todo) => {
    const { a, leo, T } = todo;
    const { run, tap, hay, type } = a;
    const tel = await telefono(a, W, H, 'es', letra);
    const { foto, atras, mide, busca, teclado, visto } = tel;
    const { general } = camino(todo, tel);
    const ver = entero(a, tel);
    const DLG = 'dialog[open]:not([inert])';
    await general();
    const PEST = (re) => `([...document.querySelectorAll('.chat header [role=tab]')].find((b) => /${re}/.test(b.innerText + b.title)))`;
    const poner = async (re) => {
      if (await a.at(PEST(re))) return busca(PEST(re));
      await busca(PEST('Chat|Mensajes'));
      await sleep(300);
      await tap('.compose .extra');
      await busca(row(re, '.menu button'));
      await sleep(900);
    };

    await poner('Tablero');
    await sleep(1200);
    await mide('tablero');
    await foto('tablero');
    const trazos = async () => (await leo.call('board', T)).length;
    const había = await trazos();
    await tap(a.boton('/^Lápiz/'));
    await a.swipe(W * 0.35, H * 0.45, W * 0.65, H * 0.55);
    ok(await hay('true') && (await (async () => { for (let i = 0; i < 40; i++) { if ((await trazos()) > había) return true; await sleep(500); } return false; })()), 'dibujar con el dedo le llega a Leo');
    await tap('.board [aria-label="Color y grosor"]');
    await sleep(300);
    await mide('color y grosor');
    await foto('tablero-colores');
    await tap('.board [aria-label="Color y grosor"]');
    await tap(a.boton('/^Seleccionar/'));
    await a.tap([W * 0.5, H * 0.5]);
    await sleep(400);
    await foto('tablero-elegido');
    await tap(a.boton('/^Texto/'));
    await a.tap([W * 0.5, H * 0.4]);
    await teclado(true);
    await type('Quedamos aquí');
    await sleep(400);
    await foto('tablero-texto');
    await teclado(false);

    await poner('Calendario');
    await sleep(900);
    await mide('calendario');
    await foto('calendario');
    await tap(a.boton('/Nuevo evento/'));
    await ver('evento', DLG);
    await tap(`${DLG} #event-title`);
    await teclado(true);
    await type('Subida al mirador');
    await sleep(300);
    ok(await visto(`${DLG} #event-title`), 'evento con teclado: el campo se ve');
    await foto('evento-teclado');
    await teclado(false);
    await busca(`${DLG} [type=submit]`);
    ok(await hay(`/Subida al mirador/.test(document.querySelector('.calendar .agenda')?.innerText ?? '')`, 8), 'crear un evento');
    await mide('calendario con evento');
    await foto('calendario-evento');

    await poner('Tareas');
    await sleep(700);
    await foto('tareas-vacio');
    await tap(a.boton('/Nueva tarea/'));
    await tap(`${DLG} #task-title`);
    await teclado(true);
    await type('Reservar el refugio');
    await foto('tarea-teclado');
    await teclado(false);
    await run(`(() => { const s = document.querySelector('${DLG} #task-member'); s.value = [...s.options].at(-1).value; s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
    await ver('tarea', DLG);
    await busca(`${DLG} [type=submit]`);
    ok(await hay(`/Reservar el refugio/.test(document.querySelector('.tasks')?.innerText ?? '')`, 8), 'crear una tarea');
    await mide('tareas');
    await foto('tareas');
    await tap('.tasks .talk');
    await sleep(700);
    await mide('conversación de una tarea');
    await foto('tarea-conversacion');
    await atras();

    await poner('Wiki');
    await sleep(700);
    await mide('wiki vacía');
    await foto('wiki-vacia');
    await tap('.wiki .bar .primary');
    await sleep(400);
    await foto('wiki-crear');
    if (await a.at('.menu button')) await tap('.menu button');
    await sleep(1500);
    await tap('.wiki .title-input');
    await type('Botiquín');
    // Por arriba: en apaisado el centro de la hoja queda fuera de la pantalla.
    await tap('.wiki [contenteditable=true] > :first-child');
    await sleep(300);
    await mide('escribir en la wiki');
    await foto('wiki-escribir');
    // Un desplegable corta sin avisar: se mide lo que ocupa su texto, con sitio para la flecha.
    const cortos = await run(`[...document.querySelectorAll('.wiki .groups select')].map((e) => {
      const c = getComputedStyle(e), g = document.createElement('canvas').getContext('2d');
      g.font = c.fontWeight + ' ' + c.fontSize + ' ' + c.fontFamily;
      const room = e.clientWidth - parseFloat(c.paddingLeft) - parseFloat(c.paddingRight) - 16;
      const text = e.selectedOptions[0].text.trim();
      return g.measureText(text).width > room ? text : '';
    }).filter(Boolean)`);
    ok(cortos.length === 0 || cortos, 'los desplegables de la wiki enseñan su texto entero');
    await teclado(true);
    for (let i = 0; i < 12; i++) {
      await type(`Venda número ${i + 1}, de las que no se pegan`);
      await a.key('Enter');
    }
    await type('ULTIMA');
    await sleep(500);
    ok(
      await run(`(() => {
        const n = getSelection().anchorNode;
        const r = (n.nodeType === 3 ? n.parentElement : n).getBoundingClientRect();
        return (r.bottom <= visualViewport.height + 1 && r.top >= 0) || [r.top, r.bottom, visualViewport.height];
      })()`),
      'wiki con teclado: se ve la línea que se escribe',
    );
    await mide('wiki con teclado');
    await foto('wiki-teclado');
    await teclado(false);
    await tap('.wiki .publish');
    ok(await hay(`!document.querySelector('.wiki .publish') && /Botiquín/.test(document.querySelector('.wiki')?.innerText ?? '')`, 10), 'publicar un artículo');
    await sleep(500);
    ok(!(await run(`/Botiquín\\S/.test(document.querySelector('.wiki').innerText)`)), 'lo escrito no se mezcla con el título');
    await mide('artículo');
    await foto('wiki-articulo');
    await tap('.wiki .back');
    await sleep(500);
    await mide('wiki');
    await foto('wiki-lista');
  });

/** Lo que cambia solo con el tiempo o según quién esté conectado. */
const VIVO = new Set(['online', 'lastTs']);
/** Dónde falta o cambia algo de `antes`. Lo que haya de más está bien. */
const falta = (antes, luego, path = '') => {
  if (antes === null || typeof antes !== 'object') return antes === luego ? [] : [`${path}: ${antes} → ${luego}`.slice(0, 160)];
  if (luego === null || typeof luego !== 'object') return [path];
  if (Array.isArray(antes) && antes.length !== luego.length) return [`${path} (${antes.length} → ${luego.length})`];
  return Object.keys(antes).flatMap((k) =>
    VIVO.has(k) || (k.startsWith('status') && !path.startsWith('me')) ? [] : falta(antes[k], luego[k], path ? `${path} › ${k}` : k),
  );
};

/**
 * Quien ya usaba la web publicada en su teléfono recibe esta: el perfil sigue
 * entero, se usa, y al volver a la publicada también. Vale tanto si la publicada
 * tiene ya aspecto de teléfono como si no. Necesita las versiones al
 * revés que los demás recorridos: la primera, la publicada (`telefono-perfil.mjs`).
 */
const publicado = (W, H) =>
  recorrido(async (todo) => {
    const { a, leo, T } = todo;
    const { run, tap, hay } = a;
    const dists = { publicada: process.argv[2], nueva: process.argv[3] };
    const sirve = (name) => todo.version(name === 'nueva' ? 'base' : 'rama');
    const DLG = 'dialog[open]:not([inert])';
    const en = `document.documentElement.dataset.tablet`;

    /** El nodo de Ana sin interfaz, con el programa de esa versión: solo cuenta lo guardado. */
    const nodo = async (version, work) => {
      const worker = readdirSync(join(dists[version], 'assets')).find((f) => /^worker-.*\.js$/.test(f));
      sirve(version);
      let listo = false;
      for (let i = 0; i < 5 && !listo; i++) {
        await a.go(`${a.origin}/vacia`);
        await sleep(1000);
        listo = await run(`new Promise((ok) => {
          const w = (window.nodo = new Worker('/assets/${worker}', { type: 'module', name: 'public' }));
          const waiting = new Map();
          let next = 1;
          window.order = (cmd, args) => new Promise((ok, no) => {
            waiting.set(next, [ok, no]);
            w.postMessage({ kind: 'call', id: next++, cmd, args });
          });
          w.onmessage = ({ data }) => {
            if (data.kind === 'ready') ok(true);
            if (data.kind === 'failed') ok(false);
            if (data.kind !== 'result') return;
            const [good, bad] = waiting.get(data.id);
            waiting.delete(data.id);
            data.ok ? good(data.value) : bad(new Error(data.error));
          };
        })`);
      }
      if (!listo) throw new Error(`el nodo de la ${version} no arranca`);
      const call = async (cmd, args = {}) => JSON.parse(await run(`order(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`));
      const r = await work(call);
      await sleep(800);
      await run('nodo.terminate()');
      return r;
    };
    /** Todo lo que hay en el perfil, más lo que la interfaz guarda en el navegador. */
    const lee = (version) =>
      nodo(version, async (call) => {
        const all = {};
        for (const c of ['me', 'security', 'contacts', 'servers', 'hiddenServers', 'gifs', 'stickerPacks', 'drafts']) all[c] = await call(c);
        all.drafts = Object.fromEntries(all.drafts.map((d) => [[d.chat, d.channel, d.thread].join(), d.text]));
        const places = [...all.contacts.map((c) => [c.name, { chat: c.chat }]), ['notas', { chat: await call('notes') }]];
        for (const s of all.servers) {
          all[`${s.name}: canales`] = await call('channels', { server: s.id });
          for (const c of all[`${s.name}: canales`])
            if (c.kind === 'text') places.push([`${s.name} #${c.name}`, { chat: s.id, channel: c.id }]);
        }
        for (const [name, at] of places) {
          for (const c of ['artifacts', 'board', 'tasks', 'calendar', 'wiki', 'mediaCounts']) all[`${name}: ${c}`] = await call(c, at);
          const list = (all[`${name}: mensajes`] = await call('messages', { ...at, limit: 100 }));
          for (const m of list) if (m.file?.ready) all[`archivo ${m.file.name}`] = await call('readFile', { id: m.file.id });
        }
        all.navegador = await run(`({ ...localStorage })`);
        return all;
      });
    const iguales = (antes, luego, name) => {
      const f = falta(antes, luego);
      ok(f.length === 0 || f.slice(0, 15), name);
    };

    // ── Con la publicada, en el teléfono ──
    const tel = await telefono(a, W, H, 'es');
    const foto = (archivo, text) => `(async () => {
      const c = new OffscreenCanvas(900, 600), g = c.getContext('2d');
      const s = g.createLinearGradient(0, 0, 0, 600);
      s.addColorStop(0, '#7fb2d6'); s.addColorStop(1, '#f3dcb8');
      g.fillStyle = s; g.fillRect(0, 0, 900, 600);
      g.fillStyle = '#4d6b52'; g.beginPath(); g.moveTo(0, 600);
      g.lineTo(270, 240); g.lineTo(500, 420); g.lineTo(675, 210); g.lineTo(900, 600); g.fill();
      const b = new Uint8Array(await (await c.convertToBlob({ type: 'image/png' })).arrayBuffer());
      // La app manda siempre una miniatura: es lo que se ve en el chat.
      const m = new OffscreenCanvas(480, 320);
      m.getContext('2d').drawImage(c, 0, 0, 480, 320);
      const thumb = btoa(String.fromCharCode(...new Uint8Array(await (await m.convertToBlob({ type: 'image/jpeg', quality: 0.7 })).arrayBuffer())));
      const upload = JSON.parse(await order('uploadBegin', {}));
      for (let i = 0; i < b.length; i += 30000)
        await order('uploadAppend', { upload, data: btoa(String.fromCharCode(...b.subarray(i, i + 30000))) });
      await order('sendFile', { ...${JSON.stringify(T)}, text: '${text}', upload, name: '${archivo}.png', mime: 'image/png', width: 900, height: 600, thumb });
    })()`;
    const dm = await nodo('publicada', async (call) => {
      await run(foto('cumbre', 'La cumbre'));
      await call('setHandle', { text: 'ana_ruta' });
      await call('setStatus', { status: 'away', text: 'De ruta' });
      const servers = await call('servers');
      const id = (name) => servers.find((s) => s.name === name).id;
      await call('setServerNotify', { server: T.chat, kind: 'all' });
      await call('setServerHidden', { server: id('Familia'), on: true });
      await call('setLinkPreviews', { on: false });
      await call('sendMessage', { chat: await call('notes'), text: 'Comprar pilas' });
      await call('addTasks', T);
      await call('taskAdd', { ...T, title: 'Reservar el refugio', member: (await call('me')).id });
      // Un tercer servidor a la vista: es lo que `load` espera ver.
      await call('createServer', { name: 'Trabajo' });
      return (await call('contacts'))[0].chat;
    });
    // Lo que la interfaz guarda aparte, tal como lo escribe ella.
    await run(`(() => {
      localStorage.setItem('friendzz.tablero.barra', 'left');
      localStorage.setItem('friendzz.emoji.recent', '["🎉"]');
      localStorage.setItem('friendzz.notices', '{"system":true,"sounds":false,"text":false}');
    })()`);
    const pulsa = (sel, text) =>
      run(`(() => {
        const b = [...document.querySelectorAll('${sel}')].find((b) => (b.title + b.ariaLabel + b.textContent).includes('${text}'));
        if (!b) throw new Error('no está ${text}');
        b.click();
      })()`);
    const listo = () => hay(`!!document.querySelector('.chat .scroller') && !document.querySelector('.chat .scroller > .skeleton')`, 20);
    const escribe = async (text) => {
      await run(`document.querySelector('.composer textarea').focus()`);
      await a.type(text);
      await sleep(1500);
    };
    const mirada = async (name) => {
      await sleep(700);
      await a.shot(name);
    };
    // Al recargar se vuelve a donde se estaba: se sale con «atrás» hasta las pestañas.
    const pestaña = async (n) => {
      for (let i = 0; i < 6 && !(await a.at('.phone-tabs button')); i++) await tel.atras();
      await tap(`.phone-tabs button:nth-child(${n})`);
      await sleep(600);
    };
    const canales = async () => {
      await pestaña(3);
      await tel.busca(row('Prueba', '.rail .list .row'));
      await tel.en('channels');
    };
    const canal = async () => {
      await tel.busca(row('general', '.sidebar .channels .row'));
      await tel.en('chat');
      ok(await listo(), 'el canal termina de cargar');
      await sleep(600);
    };
    /** El programa que tiene cada versión y el que ha cargado la página. */
    const programa = (version) =>
      /<script[^>]*src="[^"]*\/(index-[^"]+\.js)"/.exec(readFileSync(join(dists[version], 'index.html'), 'utf8'))?.[1];
    const carga = async (version) =>
      run(`[...document.scripts].some((s) => s.src.endsWith(${JSON.stringify(`/${programa(version)}`)}))`);
    if (programa('nueva') === programa('publicada')) console.log('  nota: la rama no cambia el programa de la web');

    sirve('publicada');
    await a.load();
    ok(await carga('publicada'), 'se empieza con la publicada');
    // La publicada puede tener ya aspecto de teléfono, o ser la de antes.
    const conTelefono = (await run(en)) === 'phone';
    console.log(`  nota: la publicada ${conTelefono ? 'tiene ya' : 'no tiene'} aspecto de teléfono`);
    if (conTelefono) {
      await pestaña(1);
      await mirada('antes-1-inicio');
      await pestaña(2);
      await tap(row('Leo', '.sidebar .contacts .row'));
      await tel.en('chat');
      await listo();
      await escribe('¿Traes la');
      await canales();
      await mirada('antes-2-servidor');
      await canal();
    } else {
      await mirada('antes-1-inicio');
      await pulsa('.sidebar .contacts .row, .sidebar .row', 'Leo');
      await listo();
      await escribe('¿Traes la');
      await pulsa('.rail .row', 'Prueba');
      await listo();
      await sleep(1000);
      await mirada('antes-2-servidor');
    }
    await escribe('Yo llevo el mapa y');
    await mirada('antes-3-chat');
    await pulsa('.chat header .tabs button', 'Tablero');
    await sleep(1200);
    await mirada('antes-4-tablero');
    await pulsa('.chat header .tabs button', 'Chat');
    if (conTelefono) {
      await a.load();
      await pestaña(4);
    } else await pulsa('.rail button', 'Ajustes');
    ok(await hay(`!!document.querySelector('${DLG}')`), 'se abren los ajustes de la publicada');
    await mirada('antes-5-ajustes');
    await a.key('Escape');
    await sleep(800);
    const antes = await lee('publicada');
    ok(
      Object.values(antes.drafts).sort().join('|') === 'Yo llevo el mapa y|¿Traes la' || antes.drafts,
      'hay dos borradores que conservar',
    );
    ok(!!antes['archivo cumbre.png'] && antes['Prueba #general: board'].length === 5, 'hay una foto y un tablero que conservar');
    ok(antes.servers.length === 3 && antes.hiddenServers.length === 1, 'hay tres servidores y uno oculto');

    // ── Recibe la nueva ──
    iguales(antes, await lee('nueva'), 'al abrirlo con la nueva, el perfil está entero');
    await a.load();
    ok(await carga('nueva'), 'llega la versión nueva sin borrar nada del navegador');
    ok((await run(en)) === 'phone', 'con aspecto de teléfono');
    await mirada('despues-0-primera-vez');
    await pestaña(1);
    await tel.en('home');
    await mirada('despues-1-inicio');
    await pestaña(3);
    await tel.en('servers');
    const nombres = await run(`[...document.querySelectorAll('.rail .list .row')].filter((b) => b.offsetWidth).map((b) => b.innerText).join()`);
    ok((['Prueba', 'Senderismo', 'Trabajo'].every((n) => nombres.includes(n)) && !nombres.includes('Familia')) || nombres, 'se ven sus servidores, y el oculto no');
    await canales();
    await mirada('despues-2-servidor');
    await canal();
    ok(await hay(`document.querySelector('.composer textarea').value === 'Yo llevo el mapa y'`, 10), 'el borrador del canal está en el campo');
    ok(await run(`document.querySelector('.chat').innerText.includes('Genial, yo llevo el café.')`), 'los mensajes se leen');
    ok(await hay(`[...document.querySelectorAll('.bubble.photo img')].some((i) => i.naturalWidth > 0)`, 20), 'la foto se ve');
    await mirada('despues-3-chat');
    await tap(`([...document.querySelectorAll('.chat header [role=tab]')].find((b) => /Tablero/.test(b.innerText)))`);
    await sleep(1500);
    await mirada('despues-4-tablero');
    await a.load();
    await pestaña(4);
    await mirada('despues-5-ajustes');
    await tel.busca(row('Notificaciones', `${DLG} .nav button`));
    await sleep(500);
    const marcas = await run(`[...document.querySelectorAll('${DLG} [role=switch]')].map((b) => b.ariaChecked).join()`);
    ok(marcas.includes('false') || marcas, 'los avisos siguen como los dejó');
    await mirada('despues-6-avisos');
    await a.load();
    await pestaña(2);
    await tap(row('Leo', '.sidebar .contacts .row'));
    ok(await hay(`document.querySelector('.composer textarea')?.value === '¿Traes la'`, 15), 'el borrador del directo está en el campo');
    // Mirarlo todo con la nueva no cambia nada. Solo se suma la nota de la primera vez.
    iguales(antes, await lee('nueva'), 'después de recorrerlo entero en el teléfono, sigue igual');

    // ── Se usa y se vuelve a la publicada ──
    await a.load();
    await canales();
    await canal();
    await tap('.composer textarea');
    // El toque deja el cursor donde cae: se sigue por el final.
    await run(`(() => { const e = document.activeElement; e.setSelectionRange(e.value.length, e.value.length); })()`);
    await a.type(' las linternas');
    await sleep(300);
    await tap('.composer .send');
    ok(
      await hay(`document.querySelector('.chat .scroller').innerText.includes('Yo llevo el mapa y las linternas')`, 10),
      'el borrador se termina y se envía desde el teléfono',
    );
    await a.type('Y otra cosa');
    await sleep(1500);
    let llega = false;
    for (let i = 0; i < 60 && !llega; i++) {
      llega = (await leo.call('messages', { ...T, limit: 20 })).some((m) => m.text === 'Yo llevo el mapa y las linternas');
      if (!llega) await sleep(500);
    }
    ok(llega, 'a Leo, que sigue en la publicada, le llega');
    const usado = await lee('nueva');
    ok(Object.values(usado.drafts).includes('Y otra cosa') || usado.drafts, 'hay un borrador nuevo');
    iguales(usado, await lee('publicada'), 'al volver a la publicada, el perfil está entero, con lo escrito en la nueva');
    await a.load();
    ok(await carga('publicada'), 'se está viendo la publicada otra vez');
    ok(((await run(en)) === 'phone') === conTelefono, 'con el aspecto que tenía');
    if (conTelefono) {
      await canales();
      await canal();
    } else {
      await pulsa('.rail .row', 'Prueba');
      await listo();
    }
    ok(await hay(`document.querySelector('.composer textarea')?.value === 'Y otra cosa'`, 10), 'en la publicada sale el borrador escrito en la nueva');
    ok(await hay(`document.querySelector('.chat .scroller').innerText.includes('las linternas')`, 10), 'y el mensaje');
    await mirada('vuelta-chat');
  });

/**
 * Lo que más daño haría en un teléfono que no se ha probado: que algo falle y
 * alguien no pueda crear su perfil, entrar o escribir. Cada avería se provoca a
 * propósito antes de que cargue la página.
 */
const averias = (W, H) =>
  recorrido(async (todo) => {
    const { a } = todo;
    const { run, tap, hay } = a;
    const tel = await telefono(a, W, H, 'es');
    const { en, atras, busca, foto } = tel;
    const { general } = camino(todo, tel);
    const roto = async (source, work) => {
      const { identifier } = await a.send('Page.addScriptToEvaluateOnNewDocument', { source });
      try {
        await work();
      } finally {
        await a.send('Page.removeScriptToEvaluateOnNewDocument', { identifier });
      }
    };
    const aspecto = () => run('document.documentElement.dataset.tablet');
    const escribir = async (text) => {
      await tap('.composer textarea');
      await a.type(text);
      await sleep(300);
      await tap('.composer .send');
      return hay(`document.querySelector('.chat .scroller').innerText.includes('${text}')`, 10);
    };
    /** Alguien nuevo, hasta Inicio. */
    const alta = async (host, name) => {
      await a.go(`http://${host}.localhost:${a.port}/`);
      ok(await hay(`!!document.querySelector('nav .btn.primary')`, 30), `${host}: sale la portada`);
      await tap('nav .btn.primary');
      ok(await hay(`!!document.querySelector('#name')`, 40), `${host}: sale el alta`);
      await tap('#name');
      await a.type(name);
      await a.key('Enter');
      return hay(`!!document.querySelector('.shell')`, 20);
    };

    // La animación de entrada: en tableta pone su telón; en teléfono, ninguno.
    // Se mira todo lo que se añade a la página, aunque se quite al momento.
    await roto(
      `window.telones = 0; document.addEventListener('DOMContentLoaded', () => new MutationObserver((all) => {
        for (const m of all) for (const n of m.addedNodes) if (n.tagName === 'CANVAS') window.telones++;
      }).observe(document.body, { childList: true }))`,
      async () => {
        await a.size(820, 1180);
        await a.load();
        ok((await run('telones')) === 1 || (await run('telones')), 'en tableta hay telón: la comprobación lo ve');
        await tel.pantalla(W, H);
        await a.load();
        await sleep(1500);
        ok((await aspecto()) === 'phone' && (await run('telones')) === 0, 'en teléfono se abre directa, sin telón');
        ok(await run(`document.querySelector('.frame').style.opacity === ''`), 'y la app se ve desde el principio');
      },
    );

    // El navegador se niega a apuntar pasos en el historial, como Safari con muchos seguidos.
    await roto(`History.prototype.pushState = () => { throw new DOMException('demasiados', 'SecurityError') }`, async () => {
      ok(await alta('sinpasos', 'Marta'), 'sin historial: se crea el perfil con Intro');
      await general();
      ok(await escribir('Sin historial'), 'sin historial: se entra en un canal y se escribe');
      await tap('.phone-back');
      ok(await en('channels'), 'sin historial: «Volver» lleva a los canales');
      await tap('.phone-back');
      ok(await en('servers'), 'sin historial: y a los servidores');
      ok((await aspecto()) === 'phone', 'sin historial: sigue como teléfono');
    });

    // Se niega solo un rato: después todo vuelve a su sitio.
    await general();
    await run(`(() => { window.bueno = history.pushState; history.pushState = () => { throw new DOMException('demasiados', 'SecurityError') } })()`);
    await tap('.phone-back');
    await en('channels');
    await busca(row('otro', '.sidebar .channels .row'));
    ok(await en('chat'), 'historial cortado a medias: se entra en otro canal');
    await run(`history.pushState = window.bueno`);
    await tap('.phone-back');
    ok(await en('channels'), 'y se vuelve');
    await busca(row('general', '.sidebar .channels .row'));
    await en('chat');
    await atras();
    ok(await en('channels'), 'recuperado, «atrás» del sistema funciona otra vez');

    // El aspecto de teléfono se rompe al empezar.
    a.logs.length = 0;
    await roto(`Object.defineProperty(History.prototype, 'state', { get() { throw new Error('avería') } })`, async () => {
      ok(await alta('roto', 'Nora'), 'teléfono roto: se crea el perfil');
      await a.load();
      ok((await aspecto()) === 'drawers', 'teléfono roto: se entra con el aspecto de tableta');
      ok(a.logs.some((l) => /aspecto de teléfono/.test(l)), 'teléfono roto: queda dicho en la consola');
      await run(`[...document.querySelectorAll('.rail .row')].find((b) => /Prueba/.test(b.innerText + b.title)).click()`);
      ok(await hay(`!!document.querySelector('.composer textarea')`, 20), 'teléfono roto: se abre un canal');
      await sleep(900);
      ok(await tel.visto('.composer textarea'), 'teléfono roto: el campo de escribir está a la vista');
      ok(await escribir('Con avería'), 'teléfono roto: se escribe');
      await foto('roto-tableta');
    });

    // Todo lo táctil se rompe.
    await roto(`VisualViewport.prototype.addEventListener = () => { throw new Error('avería') }`, async () => {
      await a.load();
      ok(await hay(`!!document.querySelector('.shell')`, 20), 'sin lo táctil: se entra igual');
    });

    // Sin :has() (Firefox 111 a 120): el navegador descarta esas reglas enteras.
    await general();
    await run(`(() => {
      const quita = (box) => {
        for (let i = box.cssRules.length - 1; i >= 0; i--) {
          const r = box.cssRules[i];
          if (r.selectorText?.includes(':has(')) box.deleteRule(i);
          else if (r.cssRules?.length) quita(r);
        }
      };
      for (const s of document.styleSheets) quita(s);
    })()`);
    await sleep(500);
    ok(await tel.visto('.composer textarea'), 'sin :has(): el campo de escribir está a la vista');
    ok(await escribir('Sin selector'), 'sin :has(): se escribe');
    await foto('sin-has-chat');
    await tap('.phone-back');
    ok(await en('channels'), 'sin :has(): se vuelve');
    await foto('sin-has-canales');

    // Firefox en Android encoge la página entera con el teclado, no solo lo visible.
    await general();
    await tap('.composer textarea');
    await tel.pantalla(W, Math.round(H * 0.5));
    ok(await tel.visto('.composer textarea'), 'página encogida por el teclado: el campo se ve');
    ok(await escribir('Con media pantalla'), 'página encogida por el teclado: se envía');
    await foto('teclado-encoge');
    await tel.pantalla(W, H);

    // Navegadores antiguos: qué se lee en cada uno.
    const lee = async (host, name) => {
      await a.go(`http://${host}.localhost:${a.port}/`);
      await sleep(4500);
      const text = await run(`document.querySelector('#app').innerText`);
      console.log(`  ${name}: ${JSON.stringify(text.slice(0, 400))}`);
      await foto(name);
      return text;
    };
    const SIN_LEER = `{ const R = RegExp; window.RegExp = new Proxy(R, { construct(t, x) { if (String(x[0]).includes('(?<!')) throw new SyntaxError('grupo'); return new t(...x); } }) }`;
    await roto(SIN_LEER, async () => {
      ok(/Actualiza el navegador/.test(await lee('viejo', 'viejo-android')), 'Android muy antiguo: pide actualizar el navegador');
      await a.send('Emulation.setUserAgentOverride', {
        userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 15_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/15.6 Mobile/15E148 Safari/604.1',
        acceptLanguage: 'es-ES',
      });
      ok(/Este iPhone necesita iOS 16\.4/.test(await lee('viejo2', 'viejo-iphone')), 'iPhone antiguo: dice qué versión hace falta');
    });
    // Entre medias: lee el programa, pero no sabe guardar. Falta en la página y en el nodo.
    await a.send('Emulation.setUserAgentOverride', { userAgent: ANDROID.replace('143.0.0.0', '100.0.0.0'), acceptLanguage: 'es-ES' });
    await a.send('Page.setBypassCSP', { enabled: true });
    const SIN_GUARDAR = `delete StorageManager.prototype.getDirectory;
      { const W = Worker; window.Worker = class extends W { constructor(u, o) {
        const code = 'delete StorageManager.prototype.getDirectory; await import(' + JSON.stringify(new URL(u, location.href).href) + ')';
        super(URL.createObjectURL(new Blob([code], { type: 'text/javascript' })), { ...o, type: 'module' });
      } } }`;
    await roto(SIN_GUARDAR, async () => {
      await a.go(`http://viejo3.localhost:${a.port}/`);
      await hay(`!!document.querySelector('nav .btn.primary')`, 30);
      await tap('nav .btn.primary');
      const claro = await hay(`/Este navegador es antiguo/.test(document.querySelector('#app').innerText)`, 30);
      console.log(`  viejo-sin-guardar: ${JSON.stringify(await run(`document.querySelector('#app').innerText.slice(0, 400)`))}`);
      await foto('viejo-sin-guardar');
      ok(claro, 'Android antiguo que no sabe guardar: pide actualizar el navegador');
    });
  });

/**
 * Varios recorridos en la misma máquina, uno detrás de otro y cada uno con su
 * Chrome y su gente: preparar una máquina por cada uno llenaría la cola. Las
 * capturas de cada uno quedan en su carpeta.
 */
export async function varios(lista) {
  const turno = process.env.TELEFONO;
  if (turno !== undefined) {
    const [que, ...datos] = lista[turno];
    return { estreno, compania, ajustes, fotos, llamada, paginas, publicado, averias }[que](...datos);
  }
  const [guion, nueva, base] = process.argv.slice(1);
  let mal = 0;
  lista.forEach(([que, W, H, extra = {}], i) => {
    const nombre = [que, `${W}x${H}`, ...Object.values(extra)].join('-');
    console.log(`── ${nombre}`);
    const { status } = spawnSync(process.execPath, [guion, nueva, base, join(salida, nombre)], {
      stdio: 'inherit',
      env: { ...process.env, TELEFONO: String(i) },
    });
    if (status === 0) return;
    mal++;
    console.log(`  MAL  ${nombre}`);
  });
  process.exit(mal ? 1 : 0);
}
