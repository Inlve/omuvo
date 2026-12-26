import assert from 'node:assert/strict';
import { mkdtemp, readFile, readdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { chromium, type Locator } from 'playwright-core';
import { createServer, preview } from 'vite';

const root = fileURLToPath(new URL('../../', import.meta.url));
const query = '?preview=design-system';
const loopback = { host: '127.0.0.1', port: 0, strictPort: true };

test('production bundles omit the design system preview', async () => {
  const dist = join(root, 'dist');
  for (const file of await readdir(dist, { recursive: true })) {
    if (!/\.(html|js|css)$/u.test(file)) continue;
    assert.doesNotMatch(
      await readFile(join(dist, file), 'utf8'),
      /design-system|ds-preview|组件橱窗/u,
      file,
    );
  }
});

test('development component gallery', { timeout: 90_000 }, async (context) => {
  const dev = await createServer({ root, server: { ...loopback, hmr: false } });
  context.after(() => dev.close());
  await dev.listen();
  const prod = await preview({ root, preview: loopback });
  context.after(() => prod.close());
  const devUrl = dev.resolvedUrls?.local[0];
  const prodUrl = prod.resolvedUrls?.local[0];
  assert.ok(devUrl && devUrl.startsWith('http://127.0.0.1:'));
  assert.ok(prodUrl && prodUrl.startsWith('http://127.0.0.1:'));

  const browser = await chromium.launch({
    ...(process.env.OMUVO_TEST_CHROME
      ? { executablePath: process.env.OMUVO_TEST_CHROME }
      : { channel: 'chrome' }),
    chromiumSandbox: true,
    args: [
      '--disable-background-networking',
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
    ],
  });
  context.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, locale: 'zh-CN' });
  page.setDefaultTimeout(6000);
  const button = (name: string) => page.getByRole('button', { name, exact: true });
  const focused = (locator: Locator) => locator.and(page.locator(':focus')).waitFor();
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.route('**/*', (route) => {
    const origin = new URL(route.request().url()).origin;
    if ([devUrl, prodUrl].includes(origin + '/')) return route.continue();
    errors.push('Unexpected network destination: ' + origin);
    return route.abort();
  });
  const attempts: string[] = [];
  await page.routeWebSocket('**/v1', (socket) => {
    attempts.push(socket.url());
    return socket.close();
  });
  await page.goto(devUrl + query);
  await page.getByRole('heading', { name: '组件橱窗' }).waitFor();
  assert.equal(await page.locator('select, .workspace').count(), 0);

  await context.test(
    'dark and light 1440×900 captures, persistence and narrow layout',
    async () => {
      const directory = await mkdtemp(join(tmpdir(), 'omuvo-design-system-'));
      context.diagnostic('Screenshots: ' + directory);
      const canvas = page.locator('.ds-preview');
      async function capture(theme: string) {
        await page.locator('html[data-theme="' + theme + '"]').waitFor();
        await page.evaluate(() => document.fonts.ready.then(() => true));
        const brand = await page
          .locator('.brand-mark')
          .first()
          .evaluate((mark) => {
            const petal = mark.querySelector('span')!;
            const color = () => getComputedStyle(petal).backgroundColor;
            const original = color();
            mark.style.color = 'var(--accent-memory)';
            const expected = getComputedStyle(mark).color;
            mark.style.color = 'var(--text-primary)';
            mark.style.setProperty('--omuvo-brand-mark', 'var(--text-primary)');
            const override = color();
            const primary = getComputedStyle(mark).color;
            mark.style.removeProperty('--omuvo-brand-mark');
            mark.style.removeProperty('color');
            return { original, expected, override, primary, restored: color() };
          });
        assert.equal(brand.original, brand.expected);
        assert.equal(brand.override, brand.primary);
        assert.notEqual(brand.override, brand.original);
        assert.equal(brand.restored, brand.original);
        assert.equal(
          await page.locator('meta[name="color-scheme"]').getAttribute('content'),
          theme,
        );
        await page.screenshot({ path: join(directory, theme + '.png'), animations: 'disabled' });
        return canvas.evaluate((element) => getComputedStyle(element).backgroundColor);
      }
      const dark = await capture('dark');
      await button('切换浅色').click();
      assert.notEqual(await capture('light'), dark);
      await page.reload();
      await button('切换深色').press('Enter');
      await page.locator('html[data-theme="dark"]').waitFor();
      await page.setViewportSize({ width: 375, height: 800 });
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      await page.setViewportSize({ width: 1440, height: 900 });
    },
  );

  await context.test('tree selection, scroll, text input, reset and apply', async () => {
    const tree = page.locator('.ds-sessions');
    const first = tree.getByRole('button', { name: '设计令牌' });
    const last = tree.getByRole('button', { name: '版本说明' });
    const top = await first.evaluate((element) => element.getBoundingClientRect().top);
    await last.scrollIntoViewIfNeeded();
    assert.ok((await first.evaluate((element) => element.getBoundingClientRect().top)) < top);
    await last.press('Enter');
    await tree.getByRole('button', { name: '版本说明', pressed: true }).waitFor();
    const input = page.getByRole('textbox', { name: '会话名称' });
    await page
      .locator('footer')
      .getByText(/版本说明/u)
      .waitFor();
    assert.equal(await input.inputValue(), '版本说明');
    await input.fill('  ');
    assert.ok(await button('应用名称').isDisabled());
    await button('还原名称').press('Space');
    assert.equal(await input.inputValue(), '版本说明');
    await input.fill('预览验收');
    await button('应用名称').press('Enter');
    await page
      .locator('footer')
      .getByText(/预览验收/u)
      .waitFor();
  });

  await context.test('select, segmented tabs, switch and document chip', async () => {
    const mode = page.getByRole('combobox', { name: '工作模式' });
    await mode.press('Enter');
    await focused(page.getByRole('option', { name: '阅读' }));
    await page.keyboard.press('ArrowDown');
    await focused(page.getByRole('option', { name: '编辑' }));
    await page.keyboard.press('Enter');
    await focused(mode);
    assert.match(await mode.innerText(), /编辑/u);
    await page.getByRole('tab', { name: '全部' }).press('ArrowRight');
    const unread = page.getByRole('tab', { name: '未读' });
    await focused(unread);
    await unread.press('Enter');
    await page.getByRole('tab', { name: '未读', selected: true }).waitFor();
    await page.locator('footer').getByText(/未读/u).waitFor();
    const toggle = page.getByRole('switch', { name: '附加文档' });
    const chip = page.getByText('DESIGN.md', { exact: true });
    await chip.waitFor();
    await toggle.press('Space');
    await chip.waitFor({ state: 'hidden' });
    assert.equal(await toggle.getAttribute('aria-checked'), 'false');
  });

  await context.test('menu action, badge, modal focus trap, popover and tooltip', async () => {
    const menu = button('会话操作');
    await menu.press('Enter');
    await page.getByRole('menuitem', { name: '置顶会话' }).press('Enter');
    await page.getByText('已置顶', { exact: true }).waitFor();
    await focused(menu);
    const details = button('查看详情');
    await details.press('Enter');
    const dialog = page.getByRole('dialog', { name: '会话详情' });
    await dialog.getByText('预览验收 · 编辑').waitFor();
    await dialog.getByRole('textbox').focus();
    for (const key of ['Tab', 'Tab', 'Shift+Tab']) {
      await page.keyboard.press(key);
      await dialog.locator(':focus').waitFor();
    }
    await page.keyboard.press('Escape');
    await focused(details);
    const trigger = button('查看上下文');
    await trigger.press('Space');
    await button('添加文档').press('Enter');
    await page.getByText('已附加 DESIGN.md').waitFor();
    await page.keyboard.press('Escape');
    await focused(trigger);
    await page.keyboard.press('Tab');
    await focused(button('了解样本'));
    const tooltip = page.getByRole('tooltip');
    await tooltip.waitFor();
    assert.match(await tooltip.innerText(), /样本仅在当前页面生效/u);
    await page.keyboard.press('Escape');
    await tooltip.waitFor({ state: 'hidden' });
    await focused(button('了解样本'));
  });

  await context.test('four statuses and 14px rings distinguish 0% from missing', async () => {
    for (const name of ['空闲', '已完成', '待确认', '失败']) {
      await page.getByText(name, { exact: true }).waitFor();
    }
    const meters = page.locator('.ds-meter');
    assert.equal(await meters.count(), 3);
    for (const [index, expected] of ['64', '0', null].entries()) {
      const meter = meters.nth(index);
      const bounds = await meter.locator('svg').boundingBox();
      assert.equal(bounds?.width, 14);
      assert.equal(bounds?.height, 14);
      assert.equal(
        await meter.evaluate(
          (element) =>
            element.querySelector('[aria-valuenow]')?.getAttribute('aria-valuenow') ?? null,
        ),
        expected,
      );
      assert.equal((await meter.innerText()).trim(), expected === null ? '未知' : expected + '%');
    }
  });

  assert.deepEqual(attempts, []);
  assert.deepEqual(errors, []);
  await context.test(
    'ordinary development and production query both mount the workbench',
    async () => {
      for (const url of [devUrl, prodUrl + query]) {
        await page.goto(url);
        await page.locator('.workspace').waitFor();
        assert.equal(await page.locator('.ds-preview').count(), 0);
      }
    },
  );
});
