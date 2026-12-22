// Pasa un guion de tableta con su navegador y sus cuentas propias, con los
// argumentos de los demás recorridos: <dist nueva> <dist de main> <carpeta>.
import { spawnSync } from 'node:child_process';
import { copyFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export function lanza(...guion) {
  const [nueva, base, salida] = process.argv.slice(2).map((p) => resolve(p));
  const vercel = new URL('../../../vercel.json', import.meta.url);
  for (const dist of [nueva, base]) copyFileSync(vercel, `${dirname(dist)}/vercel.json`);
  const { status } = spawnSync(fileURLToPath(new URL('corre.sh', import.meta.url)), guion, {
    stdio: 'inherit',
    env: { ...process.env, NUEVA: dirname(nueva), BASE: dirname(base), SALIDA: salida, TOPE: '900' },
  });
  process.exit(status ?? 1);
}
