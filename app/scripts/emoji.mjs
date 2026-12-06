// Genera la lista de emojis que lleva la app, con nombres en español para
// buscarlos. Se ejecuta a mano al actualizar `emojibase-data`:
//
//     node scripts/emoji.mjs
import { readFileSync, writeFileSync } from 'node:fs';

const read = (name) =>
  JSON.parse(readFileSync(new URL(`../node_modules/emojibase-data/es/${name}`, import.meta.url)));
/** Los más nuevos aún no los pintan muchos sistemas. */
const MAX_VERSION = 15;
const fold = (s) =>
  s
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase();

const names = new Map(read('messages.json').groups.map((g) => [g.order, g.message]));
const groups = new Map();
for (const e of read('data.json').sort((a, b) => a.order - b.order)) {
  // Fuera las piezas sueltas (tonos de piel, letras de bandera).
  if (e.group === undefined || e.group === 2 || e.version > MAX_VERSION) continue;
  const words = [...new Set(fold([e.label, ...(e.tags ?? [])].join(' ')).split(/\s+/))].join(' ');
  if (!groups.has(e.group)) groups.set(e.group, []);
  groups.get(e.group).push([e.emoji, e.label, words]);
}
const out = [...groups.entries()]
  .sort((a, b) => a[0] - b[0])
  .map(([order, emojis]) => ({ name: names.get(order), emojis }));
writeFileSync(new URL('../src/lib/emoji-data.json', import.meta.url), JSON.stringify(out));
console.log(out.map((g) => `${g.name}: ${g.emojis.length}`).join('\n'));
