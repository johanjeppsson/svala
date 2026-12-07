import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// `npm run dev` serves the UI with hot reload and forwards API calls to a running Svala server.
const target = process.env.SVALA_SERVER ?? 'http://127.0.0.1:8580';

export default defineConfig({
  plugins: [svelte()],
  server: { proxy: { '/api': { target, changeOrigin: true } } },
  build: { outDir: 'dist', emptyOutDir: true, sourcemap: false },
});
