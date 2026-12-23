import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  root: 'ui',
  plugins: [svelte()],
  build: { outDir: '../ui-dist', emptyOutDir: true, target: ['safari15', 'chrome110'] },
});
