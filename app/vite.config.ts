import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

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
  build: { target: 'es2022' },
}));
