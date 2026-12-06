// Genera las listas de emojis que lleva la app, una por idioma, con los
// nombres por los que se buscan. Se ejecuta a mano al actualizar
// `emojibase-data`:
//
//     node scripts/emoji.mjs
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';

const LOCALES = ['es', 'en', 'fr', 'de', 'pt', 'it'];
const read = (locale, name) =>
  JSON.parse(
    readFileSync(new URL(`../node_modules/emojibase-data/${locale}/${name}`, import.meta.url)),
  );
/** Los más nuevos aún no los pintan muchos sistemas. */
const MAX_VERSION = 15;
const fold = (s) =>
  s
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase();

const dir = new URL('../src/lib/emoji/', import.meta.url);
mkdirSync(dir, { recursive: true });
for (const locale of LOCALES) {
  const names = new Map(read(locale, 'messages.json').groups.map((g) => [g.order, g.message]));
  const groups = new Map();
  for (const e of read(locale, 'data.json').sort((a, b) => a.order - b.order)) {
    // Fuera las piezas sueltas (tonos de piel, letras de bandera).
    if (e.group === undefined || e.group === 2 || e.version > MAX_VERSION) continue;
    const words = [...new Set(fold([e.label, ...(e.tags ?? [])].join(' ')).split(/\s+/))].join(' ');
    if (!groups.has(e.group)) groups.set(e.group, []);
    groups.get(e.group).push([e.emoji, e.label, words]);
  }
  const out = [...groups.entries()]
    .sort((a, b) => a[0] - b[0])
    .map(([order, emojis]) => ({ name: names.get(order), emojis }));
  writeFileSync(new URL(`${locale}.json`, dir), JSON.stringify(out));
  console.log(`${locale}: ${out.map((g) => g.emojis.length).join(' ')}`);
}
