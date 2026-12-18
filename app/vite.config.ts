import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { readFileSync } from 'node:fs';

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

export default defineConfig(({ command }) => ({
  // En desarrollo los estilos van dentro del propio componente. Como archivos
  // aparte, la ventana de Tauri los pide por adelantado al arrancar (recuerda
  // qué cargó la vez anterior), antes de que Vite haya compilado el componente,
  // y ese componente se queda sin estilos.
  plugins: [svelte({ emitCss: command !== 'serve' })],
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
