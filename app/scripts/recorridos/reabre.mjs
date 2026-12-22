// Abre con esta versión dos perfiles hechos y cortados con la de antes, y mira
// que se vea lo que esperaba. No abre el navegador: compila las dos.
// aparte: compila dos versiones; se pide por su nombre
import { execFileSync } from 'node:child_process';
import { appendFileSync, mkdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const aqui = dirname(fileURLToPath(import.meta.url));
const raiz = resolve(aqui, '..', '..', '..');
const ANTES = '95ea5b7b2e581e7314de47e139672216dcce5737';
const trabajo = resolve(raiz, '..', 'reabre-trabajo');
const antes = join(trabajo, 'antes');
const perfiles = join(trabajo, 'hechos');
mkdirSync(perfiles, { recursive: true });

// Cada versión compila en su carpeta: compartida, cargo reusaría la otra.
const env = { ...process.env, REABRE_DIR: perfiles, CARGO_TERM_COLOR: 'never' };
function haz(cwd, orden, ...args) {
  console.log(`$ ${orden} ${args.join(' ')}`);
  const t = Date.now();
  execFileSync(orden, args, { cwd, env, stdio: 'inherit' });
  console.log(`  ${Math.round((Date.now() - t) / 1000)} s`);
}
const prueba = (cwd) =>
  haz(cwd, 'cargo', 'test', '-q', '-p', 'friendzz-core', '--lib', 'node::reabre_tests::mide_reabrir', '--', '--exact', '--nocapture', '--include-ignored');

try {
  haz(raiz, 'sudo', 'apt-get', 'update', '-qq');
  haz(raiz, 'sudo', 'apt-get', 'install', '-y', '-qq', 'libasound2-dev', 'libpulse-dev');
  haz(raiz, 'git', 'fetch', '-q', '--depth', '1', 'origin', ANTES);
  haz(raiz, 'git', 'worktree', 'add', '-q', '--detach', antes, ANTES);
  appendFileSync(join(antes, 'crates/core/src/node.rs'), readFileSync(join(aqui, 'comun', 'reabre-antes.rs'), 'utf8'));
  console.log('La versión de antes:');
  prueba(antes);
  console.log('Esta versión:');
  prueba(raiz);
  console.log('✓ se ve lo que esperaba');
} catch (e) {
  console.log(`✗ ${e.message}`);
  process.exit(1);
}
