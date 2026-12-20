// Las licencias de lo que no es nuestro y se publica con la web. Se sacan de
// los paquetes instalados al compilar, así el texto es siempre el de la
// versión que va dentro. La app las enseña en Ajustes → Acerca de.
import { existsSync, readdirSync, readFileSync, realpathSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import type { Plugin } from 'vite';

/** Los paquetes que acaban en lo publicado, con los que arrastran. */
const PACKAGES = [
  'svelte',
  'clsx',
  'esm-env',
  'pdfjs-dist',
  'prosemirror-commands',
  'prosemirror-dropcursor',
  'prosemirror-gapcursor',
  'prosemirror-history',
  'prosemirror-inputrules',
  'prosemirror-keymap',
  'prosemirror-model',
  'prosemirror-schema-list',
  'prosemirror-state',
  'prosemirror-tables',
  'prosemirror-transform',
  'prosemirror-view',
  'orderedmap',
  'rope-sequence',
  'w3c-keyname',
  '@tauri-apps/api',
  // De aquí salen las listas de `lib/emoji/`.
  'emojibase-data',
];

/** Lo que viaja en `pdfjs/` con licencia propia. */
const PDFJS = [
  ['Adobe CMap', 'BSD-3-Clause', 'cmaps/LICENSE'],
  ['Foxit fonts (PDFium)', 'BSD-3-Clause', 'standard_fonts/LICENSE_FOXIT'],
  ['Liberation Fonts (pdf.js)', 'GPL-2.0 + exception', 'standard_fonts/LICENSE_LIBERATION'],
  ['Compact ICC Profiles', 'CC0-1.0', 'iccs/LICENSE'],
  ['JBIG2 (PDFium)', 'BSD-3-Clause, Apache-2.0', 'wasm/LICENSE_JBIG2', 'wasm/LICENSE_PDFJS_JBIG2'],
  ['OpenJPEG', 'BSD-2-Clause', 'wasm/LICENSE_OPENJPEG', 'wasm/LICENSE_PDFJS_OPENJPEG'],
  ['qcms', 'MIT', 'wasm/LICENSE_QCMS', 'wasm/LICENSE_PDFJS_QCMS'],
];

/** Lo que está copiado en el repositorio, con su texto en `licenses/`. */
const OWN = [
  ['Lucide', '', 'ISC, MIT', 'lucide.txt'],
  // Las letras de `public/fonts/`, con las que el conversor escribe los PDF.
  ['Liberation Fonts', '2.1.5', 'OFL-1.1', 'liberation.txt', 'https://github.com/liberationfonts/liberation-fonts'],
];

/** Dónde está el original, para lo que pide ofrecerlo (GPL). */
const SOURCES: Record<string, string> = {
  'Liberation Fonts (pdf.js)': 'https://github.com/liberationfonts/liberation-1.7-fonts',
};

const here = import.meta.dirname;

/** La carpeta de un paquete, aunque solo lo tenga otro como dependencia. */
function folder(name: string): string {
  const from = [here, ...PACKAGES.map((p) => join(here, 'node_modules', p))].filter((p) => existsSync(p));
  for (const start of from) {
    for (const base of createRequire(join(realpathSync(start), 'x.js')).resolve.paths(name) ?? []) {
      if (existsSync(join(base, name, 'package.json'))) return realpathSync(join(base, name));
    }
  }
  throw new Error(`No está instalado «${name}», que se anuncia en licenses.ts`);
}

interface License {
  name: string;
  version: string;
  license: string;
  text: string;
  url?: string;
}

function collect() {
  const list: License[] = PACKAGES.map((name) => {
    const dir = folder(name);
    const info = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
    const texts = readdirSync(dir).filter((f) => /^licen[cs]e/i.test(f));
    if (texts.length === 0) throw new Error(`«${name}» no trae el texto de su licencia`);
    return {
      name,
      version: info.version as string,
      license: info.license as string,
      text: texts.map((f) => readFileSync(join(dir, f), 'utf8').trim()).join('\n\n\n'),
    };
  });
  const pdfjs = folder('pdfjs-dist');
  for (const [name, license, ...files] of PDFJS) {
    const text = files.map((f) => readFileSync(join(pdfjs, f), 'utf8').trim()).join('\n\n\n');
    list.push({ name, version: '', license, text, url: SOURCES[name] });
  }
  for (const [name, version, license, file, url] of OWN) {
    list.push({ name, version, license, text: readFileSync(join(here, 'licenses', file), 'utf8').trim(), url });
  }
  list.sort((a, b) => a.name.replace('@', '').localeCompare(b.name.replace('@', ''), 'en'));
  return JSON.stringify(list);
}

/** Las del núcleo en Rust, que Vite no ve: las prepara quien lo compila. */
const core = () => readFileSync(join(here, 'licenses/nucleo.json'), 'utf8');

/** Sirve `licenses.json` y `licenses-core.json`, y comprueba que no falte la de nada publicado. */
export function licenses(): Plugin {
  return {
    name: 'friendzz-licenses',
    configureServer(server) {
      server.middlewares.use('/licenses.json', (_req, res) => {
        res.setHeader('Content-Type', 'application/json');
        res.end(collect());
      });
      server.middlewares.use('/licenses-core.json', (_req, res) => {
        res.setHeader('Content-Type', 'application/json');
        res.end(core());
      });
    },
    generateBundle(_options, bundle) {
      for (const chunk of Object.values(bundle)) {
        if (chunk.type !== 'chunk') continue;
        for (const id of chunk.moduleIds) {
          const name = /.*\/node_modules\/((?:@[^/]+\/)?[^/]+)\//.exec(id)?.[1];
          if (name && !PACKAGES.includes(name)) {
            this.error(`Falta «${name}» en licenses.ts: se publica y hay que enseñar su licencia.`);
          }
        }
      }
      this.emitFile({ type: 'asset', fileName: 'licenses.json', source: collect() });
      this.emitFile({ type: 'asset', fileName: 'licenses-core.json', source: core() });
    },
  };
}

