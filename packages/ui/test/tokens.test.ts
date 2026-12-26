import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const entry = new URL(import.meta.resolve('@omuvo/ui/tokens.css'));
const css = readFileSync(entry, 'utf8');

function theme(name: string) {
  const block = css.split(`html[data-theme='${name}']`)[1]?.split('}')[0];
  assert.ok(block);
  const declarations = [...block.matchAll(/--([\w-]+):\s*([^;]+);/g)];
  const values = new Map(declarations.map(([, key, value]) => [key, value]));
  assert.equal(values.size, declarations.length);
  for (const [, key] of block.matchAll(/var\(--([\w-]+)\)/g)) {
    assert.ok(values.has(key), `Missing ${name} token ${key}`);
  }
  return values;
}

test('the default dark theme and light theme share a complete palette and semantic keys', () => {
  assert.match(css, /:root,\s*html\[data-theme='dark'\]/);
  const dark = theme('dark');
  const light = theme('light');
  assert.deepEqual(new Set(light.keys()), new Set(dark.keys()));
  for (let step = 0; step < 12; step++) assert.ok(dark.has(`neutral-${step}`));
  for (const hue of ['green', 'amber', 'red', 'indigo']) {
    for (const step of [1, 5, 6, 7]) assert.ok(dark.has(`${hue}-${step}`));
  }
  assert.equal(dark.get('bg-chrome'), 'var(--neutral-1)');
  assert.equal(light.get('bg-chrome'), 'var(--neutral-0)');
  assert.equal(dark.get('neutral-1'), '#09090b');
  assert.equal(light.get('neutral-0'), '#ebedf1');
});

test('both variable fonts resolve to packaged WOFF2 files with licenses', () => {
  const files = [...css.matchAll(/url\(['"]?([^'")]+)['"]?\)/g)];
  assert.equal(files.length, 2);
  for (const family of ['inter', 'jetbrains-mono']) {
    const path = `./fonts/${family}-latin-wght-normal.woff2`;
    assert.ok(files.some(([, url]) => url === path));
    assert.equal(readFileSync(new URL(path, entry)).toString('ascii', 0, 4), 'wOF2');
    const license = readFileSync(new URL(`./fonts/${family}-OFL.txt`, entry), 'utf8');
    assert.match(license, /SIL OPEN FONT LICENSE Version 1\.1/i);
  }
});
