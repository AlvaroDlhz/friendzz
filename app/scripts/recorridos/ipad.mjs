// Un iPad simulado: se reconoce, aconseja instalar la web y avisa de entrar
// cada semana. Es Chrome haciéndose pasar por Safari: no sustituye a un iPad.
// necesita: app/src/lib/tablet.svelte.ts app/src/lib/homeScreen.ts
import { medidor } from './comun/medir.mjs';
import { ok, recorrido, sleep, until } from './comun/recorrido.mjs';

await recorrido(async ({ a, T }) => {
  const mide = medidor(a);
  const { hay } = a;
  await a.send('Emulation.setUserAgentOverride', {
    userAgent:
      'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15',
  });
  await a.send('Page.addScriptToEvaluateOnNewDocument', {
    source: `window.GestureEvent=class{};if(navigator.storage){navigator.storage.persist=async()=>true;navigator.storage.persisted=async()=>true}`,
  });
  const TAMAÑOS = [
    ['h', 1180, 820],
    ['v', 820, 1180],
    ['m', 507, 768, 1024, 768],
    ['m2', 590, 820, 1180, 820],
  ];
  const todas = async (n) => {
    for (const [s, ...d] of TAMAÑOS) {
      await a.size(...d);
      await sleep(300);
      const r = await mide();
      const v = r.o.length + r.letra.length + r.fuera.length + (r.sobra > 0);
      ok(v === 0 || JSON.stringify(r).slice(0, 600), `${n} ${s}: tamaños`);
      await a.shot(`ip-${n}-${s}`);
    }
    await a.size(1180, 820);
  };
  await a.size(1180, 820);
  await a.go(`http://ipad${Date.now() % 1e6}.localhost:${a.port}/`);
  await sleep(2000);
  ok(
    (await a.run(`document.documentElement.dataset.tablet`)) === 'columns',
    'un iPad se reconoce con la regla compartida',
  );
  await until(
    'portada',
    () =>
      a.run(
        `(()=>{const b=[...document.querySelectorAll('nav button')].find(b=>/Abrir friendzz|Open friendzz/.test(b.innerText));b?.click();return !!b})()`,
      ),
    15,
  );
  ok(
    await hay(`!!document.querySelector('main > section > ol')`),
    'antes de crear el perfil sale el consejo de instalarla',
  );
  await todas('intro');
  await a.tap('main > section > .btn');
  ok(await hay(`!!document.querySelector('#name')`, 30), 'continuar sin añadirla lleva al alta');
  await a.go(`${a.origin}/`);
  await sleep(1500);
  await a.run(`localStorage.removeItem('friendzz.avisoIpad')`);
  await a.load();
  ok(await hay(`!!document.querySelector('.banner .act')`), 'con perfil sale el aviso de entrar cada semana');
  await todas('aviso');
  await a.size(507, 768, 1024, 768);
  ok(
    await a.run(
      `(()=>{const c=document.querySelector('.content').getBoundingClientRect();return c.bottom<=innerHeight+1&&c.height>300})()`,
    ),
    'con el aviso puesto la app sigue cabiendo',
  );
  ok(
    /también puede borrarse/.test(await a.run(`document.querySelector('.banner').innerText`)),
    'el aviso dice que el perfil viejo también puede borrarse',
  );
  await a.tap('.banner .act');
  ok(await a.run(`!document.querySelector('.banner .act')`), 'Entendido lo cierra');
  await a.load();
  await sleep(1500);
  ok(await a.run(`!document.querySelector('.banner .act')`), 'y no vuelve');
  ok(/también puede borrarse/.test(await a.run(`document.body.innerText`)) === false, 'cerrado del todo');
  // Abierta por un aviso: el destino viene en la dirección y se quita.
  for (const [n, h] of [
    ['bueno', encodeURIComponent(JSON.stringify(T))],
    ['cortado', '%7B%22chat%'],
    ['ajeno', encodeURIComponent(JSON.stringify({ chat: 'f'.repeat(64) }))],
  ]) {
    // Desde otra página, para que la app arranque de nuevo, y saltando como al pulsar.
    await a.go(`${a.origin}/vacia`);
    await a.run(`setTimeout(()=>{location.href='/#aviso=${h}'})`);
    ok(await hay(`!!document.querySelector('.shell')`, 30), `aviso ${n}: la app se abre`);
    await sleep(1500);
    ok(await a.run(`location.hash===''`), 'y la dirección queda limpia');
    if (n === 'bueno')
      ok(
        await a.run(
          `!!document.querySelector('.composer')&&/general/.test(document.querySelector('.chat header').innerText)`,
        ),
        'y lleva a su conversación',
      );
  }
});
