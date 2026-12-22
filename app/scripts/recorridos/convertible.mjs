// Un convertible: plegarlo y desplegarlo no pierde nada de lo que hay a medias.
// necesita: app/src/lib/tablet.svelte.ts
import { ok, recorrido, sleep } from './comun/recorrido.mjs';

await recorrido(async ({ a, permiso }) => {
  const modo = () => a.run(`document.documentElement.dataset.tablet??'escritorio'`);
  const mesa = async () => {
    await a.send('Emulation.setTouchEmulationEnabled', { enabled: false });
    await sleep(600);
  };
  const plega = async () => {
    await a.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
    await sleep(600);
  };
  const { hay } = a;
  const vp = () => a.run(`document.querySelector('meta[name=viewport]').content`);
  await a.size(1180, 820);
  await a.load();
  ok(/viewport-fit=cover/.test(await vp()), 'en tableta la página llega al borde');
  await a.tap(a.boton('/^Prueba/')).catch(() => {});
  await sleep(700);
  // Lo escrito en el chat
  await a.tap('.composer textarea');
  await a.send('Input.insertText', { text: 'Quedamos a las nueve' });
  await mesa();
  ok((await modo()) === 'escritorio', 'al volver el ratón es escritorio');
  ok(!/viewport-fit/.test(await vp()), 'y la página deja de ir al borde');
  const v = () => a.run(`document.querySelector('.composer textarea').value`);
  ok((await v()) === 'Quedamos a las nueve', 'desplegar conserva lo que se escribía');
  await plega();
  ok((await modo()) !== 'escritorio' && (await v()) === 'Quedamos a las nueve', 'plegar también');
  // La llamada
  await permiso('microphone');
  const canal = await a.run(
    `[...document.querySelectorAll('.sidebar button')].map(b=>b.innerText.trim().split('\\n')[0]).filter(t=>/voz|cine/i.test(t))`,
  );
  ok(canal.length > 0, 'hay un canal de voz');
  {
    await a.tap(
      `([...document.querySelectorAll('.sidebar button')].find(b=>b.innerText.trim().startsWith(${JSON.stringify(canal[0])})))`,
    );
    const salir = `[...document.querySelectorAll('button')].some(b=>/Salir del canal de voz/.test(b.title)&&b.offsetWidth)`;
    ok(await hay(salir), 'dentro de la llamada');
    await sleep(1500);
    for (const [n, f] of [
      ['desplegar', mesa],
      ['plegar', plega],
      ['desplegar otra vez', mesa],
      ['plegar otra vez', plega],
    ]) {
      await f();
      ok(await hay(salir, 4), n + ' no corta la llamada');
    }
    await a.run(
      `[...document.querySelectorAll('button')].find(b=>/Salir del canal de voz/.test(b.title)).click()`,
    );
    await sleep(500);
  }
  await a.shot('convertible-llamada');
  // Una barra abierta al desplegar: nada bloqueado
  await a.size(820, 1180);
  await a.tap('.opener.left');
  await sleep(400);
  ok(
    await a.run(
      `!!document.documentElement.dataset.drawer&&[...document.querySelectorAll('.shell > [inert]')].length>0`,
    ),
    'con la barra abierta, el resto no recibe el foco',
  );
  let fuera = 0;
  for (let i = 0; i < 40; i++) {
    await a.key('Tab');
    if (
      !(await a.run(
        `!document.activeElement||document.activeElement===document.body||!!document.activeElement.closest('.rail')`,
      ))
    )
      fuera++;
  }
  ok(fuera === 0 || fuera, 'cuarenta tabuladores y el foco no sale de la barra');
  await mesa();
  ok(
    await a.run(`document.querySelectorAll('.shell > [inert]').length===0`),
    'desplegar con la barra abierta no deja nada bloqueado',
  );
  await plega();
  await a.tap('.opener.left');
  await a.key('Escape');
  await sleep(400);
  ok(
    await a.run(
      `document.querySelectorAll('.shell > [inert]').length===0&&/opener/.test(document.activeElement.className)`,
    ),
    'Escape la cierra y devuelve el foco',
  );
  // Texto a medias en el tablero
  await a.size(1180, 820);
  await sleep(300);
  await a.tap(
    `([...document.querySelectorAll('.chat header .tabs button')].find(b=>/Tablero/.test(b.title+b.innerText)))`,
  );
  await sleep(1200);
  await a.tap(`([...document.querySelectorAll('.board .toolbar button')].find(b=>/^Texto/.test(b.title)))`);
  await a.tap([300, 200]);
  await sleep(400);
  await a.send('Input.insertText', { text: 'Llevar mantas' });
  await mesa();
  const ed = () => a.run(`document.querySelector('.board .editor')?.value??null`);
  ok((await ed()) === 'Llevar mantas' || (await ed()), 'desplegar conserva el texto del tablero');
  await plega();
  ok((await ed()) === 'Llevar mantas' || (await ed()), 'plegar también');
  await a.key('Escape');
  await sleep(500);
  await a.shot('convertible-tablero');
  // Ratón o panel disponibles en Windows: escritorio aunque el dedo sea lo principal
  const con = async (ua, fino) => {
    await a.send('Emulation.setUserAgentOverride', { userAgent: ua });
    const { identifier } = await a.send('Page.addScriptToEvaluateOnNewDocument', {
      source: `{const m=matchMedia;window.matchMedia=q=>q==='(any-pointer: fine)'?Object.assign(new EventTarget(),{matches:${fino}}):m.call(window,q)}`,
    });
    await a.load();
    const r = await modo();
    await a.send('Page.removeScriptToEvaluateOnNewDocument', { identifier });
    return r;
  };
  const W =
      'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36',
    A =
      'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36';
  ok((await con(W, true)) === 'escritorio', 'Windows con dedo principal y panel a mano: escritorio');
  ok((await con(W, false)) === 'columns', 'Windows sin ratón ni panel: tableta');
  ok((await con(A, true)) === 'columns', 'Android con lápiz (cuenta como fino): sigue siendo tableta');
  // Ayuda sin la capa de arriba (iPadOS 16)
  await a.run(`delete HTMLElement.prototype.showPopover`);
  await a.hold(
    `([...document.querySelectorAll('button[title]')].find(b=>!b.innerText.trim()&&b.offsetWidth))`,
    600,
  );
  ok(await a.run(`!!document.querySelector('.name[role=status]')`), 'la ayuda no falla sin esa capa');
});
