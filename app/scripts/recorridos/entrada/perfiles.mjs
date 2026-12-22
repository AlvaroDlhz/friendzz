// Crea los perfiles inventados: vacío, muchos (mensajes) y fotos.
import { serve, launch, person, S, DIST } from './lib.mjs';
import { readFileSync, readdirSync } from 'node:fs';
const dist = DIST, PORT = 5291, F = import.meta.dirname + '/fotos';
const web = await serve(PORT, dist); const chrome = await launch(S + '/chrome');
const img = readdirSync(F).map((f) => readFileSync(`${F}/${f}`).toString('base64'));
const icon = readdirSync(F + '/../icono').map((f) => readFileSync(`${F}/../icono/${f}`).toString('base64'));
const mini = readdirSync(F).map((f) => readFileSync(`${import.meta.dirname}/mini/${f}`).toString('base64'));
/** Las medidas de `fotos/`, en orden. */
const SIZE = [[960,640],[640,960],[800,800],[1200,675],[720,900],[1000,500],[900,1200],[640,640],[1280,720],[700,1050],[960,720],[600,800]];
const at = (h) => person(chrome, `http://${h}.localhost:${PORT}`, dist);
const NAMES = ['Marina Soler', 'Diego', 'Lucía Fernández', 'Tomás', 'Nerea Gil', 'Hugo', 'Irene Castro', 'Pablo', 'Sofía Ramírez de la Torre', 'Leo'];
const SERV = ['Cine de los jueves', 'Ajedrez', 'Vecinos del barrio', 'Fotografía', 'Rust en español', 'Viajes', 'Música', 'Huerto', 'Cocina', 'Lectura', 'Montaña', 'Juegos de mesa'];
const t0 = Date.now(); const say = (x) => console.log(((Date.now() - t0) / 1000).toFixed(1), x);
try {

  const codes = [];
  for (let i = 0; i < NAMES.length; i += 5) codes.push(...await Promise.all(NAMES.slice(i, i + 5).map(async (name, j) => { const p = await at('c' + (i + j)); await p.call('setName', { name }); const c = await p.call('friendCode'); await p.close(); return c; })));
  say('contactos');
  { const p = await at('vacio'); await p.call('setName', { name: 'Alex' }); await p.close(); say('vacio'); }
  for (const who of process.env.PERFILES.split(' ')) {
    const p = await at(who === 'fotos' ? 'album' : 'muchos'); await p.call('setName', { name: 'Alex Prueba' });
    if (who === 'fotos') await p.call('setAvatar', { data: icon[0] });
    for (const code of codes) await p.call('addContact', { code });
    const cs = await p.call('contacts'); if (who === 'muchos') console.log(cs.map((c) => c.name).join(', '));
    for (const [i, c] of cs.entries()) await p.call('sendMessage', { chat: c.chat, text: ['¿Quedamos el sábado?', 'Te paso luego las fotos del viaje, que son un montón y pesan bastante', 'Vale 👍', 'Mañana te cuento'][i % 4] });
    const many = who === 'fotos' ? 40 : 12;
    for (let i = 0; i < many; i++) await p.call('createServer', { name: SERV[i % 12] + (i > 11 ? ' ' + (i + 1) : '') });
    const servers = await p.call('servers');
    if (who === 'fotos') { for (const [i, s] of servers.entries()) await p.call('setServerIcon', { server: s.id, data: icon[(i + 1) % icon.length] });
      const chat = servers[0].id; const channel = (await p.call('channels', { server: chat })).find((c) => c.kind === 'text').id; const at = { chat, channel };
      for (const [i, data] of img.entries()) { const upload = await p.call('uploadBegin'); await p.call('uploadAppend', { upload, data });
        await p.call('sendFile', { ...at, text: i % 3 ? '' : 'Mira esta', upload, name: `foto-${i}.webp`, mime: 'image/webp', thumb: mini[i], width: SIZE[i][0], height: SIZE[i][1] }); await p.call('sendMessage', { ...at, text: 'Una más de la excursión' }); }
      for (const n of [1, 2, 3]) { const upload = await p.call('uploadBegin'); await p.call('uploadAppend', { upload, data: readFileSync(`${F}/../gif/${n}.gif`).toString('base64') }); await p.call('sendFile', { ...at, text: '', upload, name: `baile-${n}.gif`, mime: 'image/gif', thumb: readFileSync(`${F}/../gif/${n}.webp`).toString('base64'), width: 160, height: 110 }); }
      await p.call('addBoard', at); }
    else { const chat = servers[0].id; const channel = (await p.call('channels', { server: chat })).find((c) => c.kind === 'text').id;
      await p.run(`(async()=>{for(let i=1;i<=3000;i++) await order('sendMessage',{chat:${JSON.stringify(chat)},channel:${JSON.stringify(channel)},text:'Mensaje '+i+' de muchos'})})()`); }
    await p.close(); say(who);
  }
} finally { await chrome.close(); web.close(); }
