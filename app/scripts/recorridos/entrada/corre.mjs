// Prepara un recorrido de la entrada y de las siluetas: sus perfiles inventados,
// la web que se prueba y una copia con más margen para preparar la animación
// (una máquina sin tarjeta gráfica tarda más de lo que la app espera).
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

/** `pasos`: cada uno, un guion de esta carpeta y sus argumentos. */
export async function corre(pasos, perfiles) {
  const [rama, , salida] = process.argv.slice(2).map((p) => resolve(p));
  mkdirSync(salida, { recursive: true });
  const trabajo = mkdtempSync(join(tmpdir(), 'entrada-'));
  const copia = join(trabajo, 'sintope');
  cpSync(rama, copia, { recursive: true });
  let cambios = 0;
  for (const f of readdirSync(join(copia, 'assets')).filter((f) => /^index-.*\.js$/.test(f))) {
    const file = join(copia, 'assets', f);
    const code = readFileSync(file, 'utf8').replace(/=900,/g, () => (cambios++, '=9000,'));
    writeFileSync(file, code);
  }
  if (cambios !== 1) throw new Error(`no encuentro el tope de la entrada (${cambios})`);
  Object.assign(process.env, { TRABAJO: trabajo, SALIDA: salida, DIST: rama, SINTOPE: copia, PERFILES: perfiles });
  for (const [guion, ...args] of [['perfiles'], ...pasos]) {
    const { status } = spawnSync(process.execPath, [join(import.meta.dirname, `${guion}.mjs`), ...args.map(String)], {
      stdio: 'inherit',
      timeout: 12 * 60_000,
    });
    if (status === 0) continue;
    console.log('✗', guion, ...args);
    process.exitCode = 1;
    // Sin perfiles no hay nada que probar; lo demás sigue, para verlo todo de una vez.
    if (guion === 'perfiles') return;
  }
}
