import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { isTheme, readTheme, saveTheme } from '../theme.ts';

test('desktop accepts only explicit appearance modes', () => {
  for (const value of [undefined, 1, null, {}, ['dark'], 'Dark', 'automatic']) {
    assert.equal(isTheme(value), false);
  }
});

test('only the theme persists outside transient Chromium profiles; malformed data fails dark', async (context) => {
  const root = await mkdtemp(join(tmpdir(), 'omuvo-theme-'));
  context.after(() => rm(root, { recursive: true, force: true }));
  const directory = join(root, 'omuvo');
  assert.equal(readTheme(directory), 'dark');
  for (const preference of ['light', 'dark', 'system'] as const) {
    assert.equal(isTheme(preference), true);
    saveTheme(directory, preference);
    assert.equal(readTheme(directory), preference);
  }
  await writeFile(join(directory, 'theme'), 'other');
  assert.equal(readTheme(directory), 'dark');
});
