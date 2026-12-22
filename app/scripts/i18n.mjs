// Comprueba las traducciones: recoge todas las frases que usa el programa
// (las de la interfaz y los errores que llegan del núcleo) y avisa de las
// que le falten o le sobren a cada idioma.
//
//     node scripts/i18n.mjs            comprueba; sale con error si falta algo
//     node scripts/i18n.mjs --keys     lista las frases, una por línea en JSON
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const root = join(app, '..');

function walk(dir, ext, out = []) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      if (name !== 'locales' && name !== 'target' && name !== 'node_modules') walk(path, ext, out);
    } else if (ext.some((e) => name.endsWith(e))) out.push(path);
  }
  return out;
}

/** El valor de un literal de JavaScript entre comillas simples. */
const unquote = (raw) => raw.replace(/\\(.)/g, '$1');
const STR = String.raw`'((?:[^'\\\n]|\\.)*)'`;

const keys = new Set();

// Interfaz: t('…'), tn(n, 'uno', 'varios') y tError('…').
for (const file of walk(join(app, 'src'), ['.ts', '.svelte'])) {
  const text = readFileSync(file, 'utf8');
  for (const m of text.matchAll(new RegExp(String.raw`\bt(?:Error)?\(\s*${STR}`, 'g'))) {
    keys.add(unquote(m[1]));
  }
  for (const m of text.matchAll(new RegExp(String.raw`\btn\(\s*[^,]+,\s*${STR},\s*${STR}`, 'g'))) {
    keys.add(unquote(m[2]));
  }
}

// Errores de la parte del navegador: se lanzan en español y la interfaz los
// traduce al enseñarlos. Pueden ir en una condición o pasar por una variable,
// así que se recoge todo texto con varias palabras, y también los de una sola
// dentro de un `new Error(…)`. Los de la consola no los ve nadie.
for (const file of walk(join(app, 'src', 'lib', 'web'), ['.ts'])) {
  if (file.includes(join('web', 'pkg'))) continue;
  const text = readFileSync(file, 'utf8')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|\s)\/\/.*$/gm, '$1')
    .replace(/\bconsole\.\w+\([^;]*;/g, '');
  for (const m of text.matchAll(new RegExp(STR, 'g'))) {
    const phrase = unquote(m[1]);
    if (/\p{L}{2,} \p{L}/u.test(phrase)) keys.add(phrase);
  }
  for (const m of text.matchAll(/\bnew Error\(([^;]*);/g)) {
    for (const lit of m[1].matchAll(new RegExp(STR, 'g'))) {
      const phrase = unquote(lit[1]);
      if (/\p{L}{3}/u.test(phrase)) keys.add(phrase);
    }
  }
}

// Núcleo: los textos de error. De los que llevan un detalle
// («red: …», «… (motivo)») solo se traduce la parte fija.
const RUST = [
  String.raw`Error::(?:Invalid|Net)\(\s*`,
  String.raw`#\[error\(`,
  String.raw`\bErr\(\s*(?:format!\(\s*)?`,
  String.raw`map_err\(\|[^|]*\|\s*(?:format!\(\s*)?`,
  String.raw`\b(?:Failed|Unsupported|Config)\(\s*(?:format!\(\s*)?`,
  String.raw`let lost = \|\| `,
  String.raw`\bformat!\(\s*`,
  // Errores del nodo del navegador (crates/web).
  String.raw`\bjs_err\(\s*`,
];
const rustString = new RegExp(`(?:${RUST.join('|')})"((?:[^"\\\\]|\\\\[\\s\\S])*)"`, 'g');
const rustFiles = walk(join(root, 'crates'), ['.rs']).filter((f) => f.includes('/src/'));
for (const file of rustFiles) {
  const text = readFileSync(file, 'utf8').split(/^#\[cfg\(test\)\]/m)[0];
  for (const m of text.matchAll(rustString)) {
    let phrase = m[1].replace(/\\\n\s*/g, '').replace(/\\"/g, '"');
    phrase = phrase.replace(/(: | \()\{[^}]*\}.*$/, '');
    if (!phrase || /[{}]/.test(phrase) || !/\p{L}{3}/u.test(phrase)) continue;
    // Consultas a la base de datos y cabeceras, que no son para personas.
    if (/\b(SELECT|INSERT|DELETE|ALTER|WHERE)\b|^bytes\b/.test(phrase)) continue;
    keys.add(phrase);
  }
}

if (process.argv.includes('--keys')) {
  for (const key of [...keys].sort((a, b) => a.localeCompare(b, 'es'))) console.log(JSON.stringify(key));
  process.exit(0);
}

/** Las claves de una tabla, leídas del propio archivo. */
function tableKeys(locale) {
  const text = readFileSync(join(app, 'src', 'lib', 'locales', `${locale}.ts`), 'utf8');
  const found = new Set();
  for (const m of text.matchAll(new RegExp(String.raw`^  (?:${STR}|"((?:[^"\\]|\\.)*)"):`, 'gm'))) {
    found.add(m[1] !== undefined ? unquote(m[1]) : JSON.parse(`"${m[2]}"`));
  }
  return found;
}

let bad = false;
for (const locale of ['en', 'fr', 'de', 'pt', 'it']) {
  const have = tableKeys(locale);
  const missing = [...keys].filter((k) => !have.has(k));
  const extra = [...have].filter((k) => !keys.has(k));
  if (missing.length === 0 && extra.length === 0) {
    console.log(`${locale}: completo (${have.size} frases)`);
    continue;
  }
  bad = true;
  console.log(`${locale}: faltan ${missing.length}, sobran ${extra.length}`);
  for (const k of missing.slice(0, 40)) console.log(`  falta  ${JSON.stringify(k)}`);
  for (const k of extra.slice(0, 40)) console.log(`  sobra  ${JSON.stringify(k)}`);
}
process.exit(bad ? 1 : 0);
