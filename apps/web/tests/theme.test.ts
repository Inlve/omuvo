import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';

const bootstrap = readFileSync(new URL('../public/theme.js', import.meta.url), 'utf8');

function launch(saved: string | null = null, blocked = false, native?: string) {
  const dataset = { theme: '' };
  const meta = { content: '' };
  const writes: string[] = [];
  let change = () => {};
  const media = {
    matches: false,
    addEventListener: (_event: string, listener: () => void) => {
      change = listener;
    },
  };
  const window = {
    omuvoNativeTheme: native && { initial: native, set: (value: string) => writes.push(value) },
    omuvoAppearance: undefined as unknown as { set(value: string): void; current(): string },
    addEventListener() {},
  };
  const localStorage = {
    getItem() {
      if (blocked) throw Error('denied');
      return saved;
    },
    setItem(_key: string, value: string) {
      if (blocked) throw Error('denied');
      saved = value;
    },
  };
  runInNewContext(bootstrap, {
    window,
    document: { documentElement: { dataset }, querySelector: () => meta },
    matchMedia: () => media,
    localStorage,
  });
  return {
    appearance: window.omuvoAppearance,
    dataset,
    meta,
    writes,
    saved: () => saved,
    preferDark(value: boolean) {
      media.matches = value;
      change();
    },
  };
}

test('first light OS visit, invalid preference and blocked storage default to dark before mount', () => {
  for (const page of [launch(), launch('invalid'), launch(null, true)]) {
    assert.equal(page.dataset.theme, 'dark');
    assert.equal(page.meta.content, 'dark');
    page.appearance.set('light');
    page.preferDark(true);
    assert.equal(page.dataset.theme, 'light');
  }
});

test('system follows live changes without overwriting the stored mode', () => {
  const page = launch('dark');
  page.appearance.set('system');
  assert.equal(page.dataset.theme, 'light');
  page.preferDark(true);
  assert.equal(page.dataset.theme, 'dark');
  assert.equal(page.meta.content, 'dark');
  assert.equal(page.saved(), 'system');
  assert.equal(launch(page.saved()).appearance.current(), 'system');
  page.appearance.set('dark');
  page.preferDark(false);
  assert.equal(page.dataset.theme, 'dark');
});

test('desktop restores before mount, notifies native only on explicit changes and survives reload', () => {
  const page = launch(null, false, 'light');
  assert.equal(page.dataset.theme, 'light');
  assert.deepEqual(page.writes, []);
  page.appearance.set('system');
  assert.deepEqual(page.writes, ['system']);
  assert.equal(launch(page.saved(), false, 'light').appearance.current(), 'system');
});
