import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { licenses } from './licenses';

/**
 * Las cabeceras que pone Vercel a toda la web (la política de seguridad,
 * entre ellas), para que `vite preview` sirva la versión compilada igual
 * que publicada.
 */
function siteHeaders(): Record<string, string> {
  const config = JSON.parse(readFileSync(new URL('./vercel.json', import.meta.url), 'utf8'));
  const all = config.headers.find((h: { source: string }) => h.source === '/(.*)');
  return Object.fromEntries(all.headers.map((h: { key: string; value: string }) => [h.key, h.value]));
}

/**
 * Lo que pdf.js pide por su nombre solo si un PDF lo usa: letras y
 * descodificadores. Se sirve en `pdfjs/` desde el propio paquete, con las
 * licencias de cada parte al lado, sin copiar megas al repositorio. Fuera
 * queda lo que ejecuta los programas de un PDF (`quickjs-eval`) y las copias
 * para navegadores sin WebAssembly, donde friendzz no funciona.
 */
function pdfjsFiles(): Plugin {
  const root = new URL('./node_modules/pdfjs-dist/', import.meta.url).pathname;
  const files = new Map([['LICENSE', join(root, 'LICENSE')]]);
  for (const dir of ['cmaps', 'standard_fonts', 'wasm', 'iccs']) {
    for (const name of readdirSync(join(root, dir))) {
      if (!/quickjs|nowasm/i.test(name)) files.set(`${dir}/${name}`, join(root, dir, name));
    }
  }
  return {
    name: 'friendzz-pdfjs',
    configureServer(server) {
      server.middlewares.use('/pdfjs/', (req, res, next) => {
        const file = files.get(decodeURIComponent((req.url ?? '').slice(1).split('?')[0]));
        if (!file) return next();
        if (file.endsWith('.wasm')) res.setHeader('Content-Type', 'application/wasm');
        res.end(readFileSync(file));
      });
    },
    generateBundle() {
      for (const [name, file] of files) {
        this.emitFile({ type: 'asset', fileName: `pdfjs/${name}`, source: readFileSync(file) });
      }
    },
  };
}

export default defineConfig(({ command }) => ({
  // En desarrollo los estilos van dentro del propio componente. Como archivos
  // aparte, la ventana de Tauri los pide por adelantado al arrancar (recuerda
  // qué cargó la vez anterior), antes de que Vite haya compilado el componente,
  // y ese componente se queda sin estilos.
  plugins: [svelte({ emitCss: command !== 'serve' }), pdfjsFiles(), licenses()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    headers: { 'Cache-Control': 'no-store' },
  },
  preview: { headers: siteHeaders() },
  build: { target: 'es2022' },
  // El nodo del navegador corre en un worker que importa el wasm.
  worker: { format: 'es' },
}));
