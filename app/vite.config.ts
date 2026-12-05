import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // La ventana de Tauri guarda los módulos entre arranques; si los reutiliza
    // sin pedirlos, Vite no compila esos componentes y se quedan sin estilos.
    headers: { 'Cache-Control': 'no-store' },
  },
  build: { target: 'es2022' },
});
