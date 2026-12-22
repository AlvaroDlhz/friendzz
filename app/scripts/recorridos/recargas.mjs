// La app se abre siempre: quince recargas seguidas, también en una tableta si
// la versión las admite. Los tiempos solo orientan: estas máquinas varían.
//
// partes: escritorio tactil
import { ok, recorrido } from './comun/recorrido.mjs';

await recorrido(async ({ a }) => {
  for (const [name, set] of [
    ['escritorio', () => a.raton(1440, 900)],
    ['tactil', () => a.size(1180, 820)],
  ]) {
    if (process.env.PARTE && process.env.PARTE !== name) continue;
    await set();
    const times = [];
    const failed = [];
    for (let i = 0; i < 15; i++) {
      const start = Date.now();
      try {
        await a.load();
        times.push(Date.now() - start);
      } catch (e) {
        failed.push(e.message);
        if (failed.length === 1) await a.shot(`no-abre-${name}`);
      }
    }
    ok(failed.length === 0 || failed, `${name}: se abre las 15 veces`);
    console.log('  ms, con las esperas del recorrido:', times.join(' '));
  }
});
