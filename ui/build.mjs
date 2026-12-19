// Gera ui/dist, que o Rust embute no executável.
import { build } from 'esbuild';
import { cpSync, mkdirSync, rmSync } from 'node:fs';

rmSync('dist', { recursive: true, force: true });
mkdirSync('dist', { recursive: true });
await build({
  entryPoints: ['src/main.ts', 'src/logs.ts', 'src/theme.js'],
  outdir: 'dist',
  bundle: true,
  minify: true,
  target: 'chrome120',
  external: ['https://*', './assets/*'],
});
for (const path of ['index.html', 'logs.html', 'assets']) cpSync(path, `dist/${path}`, { recursive: true });
