import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

const root = fileURLToPath(new URL('../', import.meta.url));
const htmlFile = new URL('../apps/web/index.html', import.meta.url);
const output = new URL('../dist/', import.meta.url);
const check = process.argv.includes('--check');
const html = await readFile(htmlFile, 'utf8');
const entryTag = /<script type="module" src="\/(src\/[^"<>]+\.[jt]sx?)"><\/script>/;
const entry = entryTag.exec(html)?.[1];
if (!entry) throw new Error('Web index is missing its local entry script');

const result = await build({
  absWorkingDir: root,
  entryPoints: { app: `apps/web/${entry}` },
  outdir: 'dist',
  bundle: true,
  minify: true,
  target: 'chrome120',
  format: 'esm',
  jsx: 'automatic',
  write: !check,
  metafile: true,
  logLevel: 'info',
});

if (!check) {
  const css = result.metafile.outputs['dist/app.css'] ? '<link rel="stylesheet" href="/app.css">\n  ' : '';
  await mkdir(output, { recursive: true });
  await writeFile(new URL('index.html', output), html.replace(entryTag, `${css}<script type="module" src="/app.js"></script>`));
}
