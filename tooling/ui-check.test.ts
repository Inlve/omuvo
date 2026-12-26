import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { checkSource, checkTokens } from './ui-check.ts';

test('theme keys must exist and match in both directions', () => {
  const dark = ':root, html[data-theme="dark"] { --bg: var(--neutral-0); }';
  const light = "[data-theme='light'] { --bg: white; }";
  assert.deepEqual(checkTokens(dark + light), []);
  assert.equal(checkTokens('').length, 2);
  assert.equal(checkTokens(dark + light.replace('--bg', '--fg')).length, 2);
  assert.match(checkTokens(dark + dark + light).join(), /duplicates/);
  assert.match(checkTokens(dark + light + '.button { color: #fff; }').join(), /literal/);
});

test('blocks literal colors and Tailwind palettes, including variants and arbitrary values', () => {
  for (const value of [
    'color: #fff',
    'fill="#12345678"',
    'bg-[#ccc]',
    'rgba(1, 2, 3, 1)',
    'text-[oklch(90%_0_0)]',
    'hover:bg-zinc-700/20',
    'dark:text-white',
    'ring-offset-blue-500',
    'border-t-neutral-300',
    'from-black',
    'var(--green-6)',
  ])
    assert.ok(checkSource('a.tsx', value).length, value);
  assert.deepEqual(checkSource('a.tsx', 'bg-canvas text-primary border-focus text-error'), []);
  assert.ok(checkSource('apps/desktop/main.ts', "backgroundColor: '#09090b',").length);
  assert.ok(checkSource('a.tsx', "backgroundColor: '#09090b',").length);
});

test('Desktop uses the dark startup token without a source color exemption', () => {
  const css = readFileSync('packages/ui/src/tokens.css', 'utf8');
  const theme = JSON.parse(readFileSync('apps/desktop/startup-theme.json', 'utf8'));
  assert.deepEqual(theme, { backgroundColor: '#09090b' });
  assert.deepEqual(checkTokens(css, theme), []);
  assert.match(checkTokens(css, { backgroundColor: '#fff' }).join(), /startup/);
  assert.match(checkTokens(css, { ...theme, extra: '#fff' }).join(), /startup/);
  const file = 'apps/desktop/main.ts';
  assert.deepEqual(checkSource(file, readFileSync(file, 'utf8')), []);
});

test('remote fonts are rejected even in the token entry and legacy CSS', () => {
  for (const value of [
    '@import "//fonts.googleapis.com/css2";',
    'src: url(https://example.org/font)',
    'new FontFace("x", "url(https://example.org/a.woff2)")',
    '<link rel="stylesheet" href="https://cdn.example.org/style.css">',
  ])
    assert.match(checkSource('a.css', value).join(), /remote/);
  assert.match(checkSource('tokens.css', '@import "//cdn.example.org/a";', true).join(), /remote/);
  assert.deepEqual(checkSource('a.css', 'src: url(./font.woff2)'), []);
});

test('legacy aliases have no exceptions, even in previously allowed sources', () => {
  for (const file of ['apps/web/src/sidebar.css', 'new.css']) {
    assert.deepEqual(checkSource(file, 'color: var(--accent-running)'), []);
    for (const alias of ['accent', 'accent-soft', 'accent-dark', 'line', 'surface', 'sidebar']) {
      assert.match(checkSource(file, 'var(--' + alias + ')').join(), /legacy/);
      assert.match(checkSource(file, '--' + alias + ': var(--bg-canvas)').join(), /legacy/);
      for (const value of [
        `var(--${alias},var(--bg-canvas))`,
        `var(  --${alias} \n , var(--bg-canvas))`,
        `var(--bg-canvas, var(--${alias} /* fallback */, transparent))`,
      ])
        assert.match(checkSource(file, value).join(), /legacy/, value);
      assert.deepEqual(checkSource(file, `var(--${alias}-detail, var(--text-primary))`), []);
    }
    assert.match(checkSource(file, 'color:#ccc').join(), /literal/);
    assert.match(checkSource(file, '@import "//fonts.example.org";').join(), /remote/);
  }
});

test('native selects have no exceptions, including previously allowed files', () => {
  for (const name of ['Composer', 'ChangesPanel', 'OrganizationDialog', 'AgentControls']) {
    const file = 'apps/web/src/' + name + '.tsx';
    const original = readFileSync(file, 'utf8');
    assert.deepEqual(checkSource(file, original), []);
    const control = '<select className="agent-select"></select>';
    assert.match(checkSource(file, original + control).join(), /new native/);
    assert.equal(checkSource(file, control + control).length, 2);
    assert.match(checkSource(file, control.replace('className', 'id')).join(), /new native/);
    assert.match(checkSource('other.tsx', control).join(), /new native/);
    assert.deepEqual(checkSource(file, ''), []);
  }
  assert.match(checkSource('a.tsx', '<select\n/>').join(), /new native/);
  assert.match(checkSource('a.html', '<SELECT></SELECT>').join(), /new native/);
  assert.match(checkSource('a.tsx', "React.createElement('select')").join(), /new native/);
  assert.deepEqual(checkSource('a.tsx', '<Select value={value} />'), []);
});
