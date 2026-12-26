import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { chromium, type Browser, type Page } from 'playwright-core';
import { build } from 'vite';

let browser: Browser;
let script: string;
let style: string;
before(async () => {
  const result = await build({
    configFile: false,
    logLevel: 'error',
    build: { write: false, lib: { entry: 'test/fixture.tsx', formats: ['iife'], name: 'Fixture' } },
    define: { 'process.env.NODE_ENV': '"production"' },
  });
  const bundle = Array.isArray(result) ? result[0] : result;
  assert.ok('output' in bundle);
  const js = bundle.output.find((item) => item.type === 'chunk');
  const css = bundle.output.find((item) => item.type === 'asset' && item.fileName.endsWith('.css'));
  assert.ok(js?.type === 'chunk' && css?.type === 'asset');
  script = js.code;
  style = String(css.source);
  browser = await chromium.launch(
    process.env.OMUVO_TEST_CHROME
      ? { executablePath: process.env.OMUVO_TEST_CHROME }
      : { channel: 'chrome' },
  );
});
after(async () => browser?.close());

function check(name: string, run: (page: Page) => Promise<void>) {
  test(name, async (t) => {
    const page = await browser.newPage({ offline: true });
    t.after(() => page.close());
    page.setDefaultTimeout(2500);
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.addStyleTag({ content: style + '.short{height:50px}' });
    await page.addScriptTag({ content: script });
    await page.locator('main button').first().waitFor();
    await run(page);
    assert.deepEqual(errors, []);
  });
}

check('disabled controls skip focus and denied changes stay controlled', async (page) => {
  await page.keyboard.press('Tab');
  const denied = page.getByRole('switch', { name: 'Denied' });
  assert.equal(await denied.getAttribute('aria-checked'), 'false');
  assert.equal(await page.locator(':focus').getAttribute('aria-label'), 'Denied');
  await page.keyboard.press('Space');
  await page.locator('output').getByText('1').waitFor();
  assert.equal(await denied.getAttribute('aria-checked'), 'false');
});
check('select and tabs navigate past disabled options', async (page) => {
  const select = page.getByRole('combobox');
  await select.press('Enter');
  await page.locator('[role=option]:focus', { hasText: 'Alpha' }).waitFor();
  await page.keyboard.press('ArrowDown');
  await page.locator('[role=option]:focus', { hasText: 'Charlie' }).waitFor();
  await page.keyboard.press('Enter');
  await page.getByRole('tab', { name: 'Charlie', selected: true }).waitFor();
  await page.getByRole('tab', { name: 'Charlie' }).press('ArrowLeft');
  await page.getByRole('tab', { name: 'Alpha', selected: true }).waitFor();
  assert.match(await select.innerText(), /Alpha/);
});
check('menu skips disabled callbacks', async (page) => {
  await page.getByRole('button', { name: 'Menu' }).press('ArrowDown');
  await page.locator('[role=menuitem]:focus').waitFor();
  assert.equal(await page.locator(':focus').innerText(), 'Allowed');
  await page.keyboard.press('Enter');
  await page.getByRole('tab', { name: 'Charlie', selected: true }).waitFor();
  assert.equal(await page.locator('output').innerText(), '0');
});
check('modal traps focus and Escape restores the trigger', async (page) => {
  await page.getByText('Open').press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Settings' });
  await dialog.locator(':focus').waitFor();
  await page.keyboard.press('Shift+Tab');
  assert.equal(await dialog.locator('input:focus').count(), 1);
  await page.keyboard.press('Escape');
  await page.locator('button:focus', { hasText: 'Open' }).waitFor();
});
check('popover restores focus and tooltip opens on focus', async (page) => {
  await page.getByText('Details').press('Enter');
  await page.getByRole('dialog', { name: 'Details' }).waitFor();
  await page.locator('button:focus', { hasText: 'Inside' }).waitFor();
  await page.keyboard.press('Escape');
  await page.locator('button:focus', { hasText: 'Details' }).waitFor();
  await page.keyboard.press('Tab');
  assert.equal(await page.getByRole('tooltip').innerText(), 'More info');
});
check(
  'unknown, non-finite, zero, fractional and full context values stay distinct',
  async (page) => {
    const rings = page.getByRole('progressbar');
    assert.deepEqual(
      await rings.evaluateAll((nodes) => nodes.map((n) => n.getAttribute('aria-valuenow'))),
      [null, null, null, '0', '23.5', '100'],
    );
    assert.equal((await rings.first().boundingBox())?.width, 14);
    assert.equal(
      (await page.getByRole('button', { name: 'Agent', pressed: true }).boundingBox())?.height,
      28,
    );
    const viewport = page.locator('.short > [tabindex="0"]');
    await viewport.press('End');
    await page.waitForFunction(
      () => document.querySelector('.short > [tabindex="0"]')!.scrollTop > 0,
    );
  },
);
