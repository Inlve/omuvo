import assert from 'node:assert/strict';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import test from 'node:test';
import type { WebSocketRoute } from 'playwright-core';
import type { Message } from '@omuvo/protocol/v1';
import { assertDefaultAgent, bootstrap, open, ready } from './fixture.ts';

const fixtureImage = {
  name: 'fixture.png',
  mimeType: 'image/png',
  buffer: Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4//8/AAX+Av4N70a4AAAAAElFTkSuQmCC',
    'base64',
  ),
};

test(
  'workbench shell supports command search, resizing and a narrow drawer with fixture sessions',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'reading');
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.name));
    await page.setViewportSize({ width: 1440, height: 900 });
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const sidebar = page.getByRole('complementary', { name: '会话侧栏' });
    const divider = page.getByRole('separator', { name: '侧栏宽度' });
    const row = button('Existing history');
    await row.waitFor();
    assert.equal((await row.boundingBox())?.height, 28);
    assert.equal((await page.getByRole('banner').boundingBox())?.height, 36);
    assert.equal(
      (await page.getByRole('navigation', { name: '功能导航' }).boundingBox())?.width,
      44,
    );
    assert.equal((await page.getByRole('contentinfo').boundingBox())?.height, 24);
    assert.equal((await sidebar.boundingBox())?.width, 292);
    const screenshots = await mkdtemp(join(tmpdir(), 'omuvo-shell-'));
    context.diagnostic('Fixture screenshots: ' + screenshots);
    const capture = async (name: string) => {
      await page
        .locator('html')
        .evaluate((element) => element.ownerDocument.fonts.ready.then(() => true));
      await page.screenshot({ path: join(screenshots, name + '.png'), animations: 'disabled' });
    };
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    await capture('welcome');
    const suggestions = page.getByRole('region', { name: '开始会话' }).getByRole('button');
    assert.equal(await suggestions.count(), 3);
    await suggestions.nth(1).press('Enter');
    assert.match(await draft.inputValue(), /计划/u);
    assert.ok(await draft.evaluate((element) => element === element.ownerDocument.activeElement));
    await draft.fill('Fixture draft');
    await page.keyboard.press('Meta+k');
    const palette = page.getByRole('dialog', { name: '搜索命令或会话' });
    await palette.getByRole('combobox').fill('Existing history');
    await page.keyboard.press('Enter');
    await page.getByRole('heading', { name: 'Existing history', exact: true }).waitFor();
    await page.getByRole('article').first().waitFor();
    await page.keyboard.press('Control+k');
    await palette.waitFor();
    await page.keyboard.press('Escape');
    await palette.waitFor({ state: 'hidden' });
    assert.equal(await row.getAttribute('aria-current'), 'page');
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'dark');
    await capture('dark');
    const color = () =>
      divider.evaluate(
        (node) => node.ownerDocument.defaultView?.getComputedStyle(node).backgroundColor,
      );
    const idle = await color();
    const bounds = await divider.boundingBox();
    assert.ok(bounds);
    const start = bounds.x + bounds.width / 2;
    await page.mouse.move(start, 200);
    assert.notEqual(await color(), idle);
    await page.mouse.down();
    await page.mouse.move(start + 48, 200, { steps: 6 });
    assert.equal(await divider.getAttribute('data-separator'), 'active');
    await page.mouse.up();
    await page.mouse.move(100, 20);
    assert.equal(await sidebar.evaluate((element) => element.clientWidth), 340);
    await divider.press('ArrowRight');
    assert.ok(((await sidebar.boundingBox())?.width ?? 0) > 340);
    const resized = await sidebar.evaluate((element) => element.clientWidth);
    await button('布局设置').click();
    assert.equal(
      await page.getByRole('slider', { name: '侧栏宽度' }).inputValue(),
      String(resized),
    );
    await page.getByRole('tab', { name: '浅色', exact: true }).click();
    await button('关闭').click();
    await button('收起侧栏').click();
    await button('展开侧栏').click();
    await sidebar.waitFor();
    assert.equal(await sidebar.evaluate((element) => element.clientWidth), resized);
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'light');
    await capture('light');
    await page.setViewportSize({ width: 390, height: 800 });
    await button('展开侧栏').click();
    await sidebar.waitFor();
    assert.equal((await sidebar.boundingBox())?.x, 44);
    await capture('narrow');
    await page.keyboard.press('Escape');
    await sidebar.waitFor({ state: 'hidden' });
    assert.equal(
      await button('展开侧栏').evaluate(
        (element) => element === element.ownerDocument.activeElement,
      ),
      true,
    );
    await button('展开侧栏').click();
    await button('新建会话').click();
    assert.equal(await draft.inputValue(), 'Fixture draft');
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^turn\/start$/mu);
    assert.deepEqual(errors, []);
  },
);

test(
  'conversation dock separates live plans and decisions from reading and protects the draft',
  { timeout: 60000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'composer');
    const screenshots = await mkdtemp(join(tmpdir(), 'omuvo-dock-'));
    context.diagnostic('Dock screenshots: ' + screenshots);
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.name));
    await page.setViewportSize({ width: 1440, height: 900 });
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    const dock = page.getByRole('region', { name: '会话操作' });
    const draft = dock.getByRole('textbox', { name: '消息', exact: true });
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const capture = async (name: string) => {
      await page
        .locator('html')
        .evaluate((element) => element.ownerDocument.fonts.ready.then(() => true));
      await page.screenshot({ path: join(screenshots, name + '.png'), animations: 'disabled' });
    };
    const picker = dock.getByRole('combobox', { name: '新会话 Agent' });
    await assertDefaultAgent(picker);
    assert.equal(
      await dock.locator('[data-session-agent-name]').getAttribute('data-session-agent-name'),
      'codex',
    );
    await capture('welcome');
    await button('Existing history').click();
    await draft.fill('Dock review');
    assert.equal((await button('发送消息').boundingBox())?.width, 26);
    await button('发送消息').click();
    const approval = dock.getByRole('region', { name: '权限审批' });
    await approval.waitFor();
    await approval.getByRole('button', { name: '拒绝', disabled: false }).waitFor();
    const plan = dock
      .locator('summary')
      .filter({ hasText: 'Review the fixture before continuing' });
    await plan.waitFor();
    assert.doesNotMatch(await plan.innerText(), /\d+\/\d+/u);
    assert.equal((await plan.locator('..').boundingBox())?.height, 28);
    await plan.press('Enter');
    await dock.locator('.markdown').getByText('Review the fixture before continuing').waitFor();
    await plan.press('Enter');
    const tool = page.locator('summary').filter({ hasText: 'Fixture tool' });
    assert.equal((await tool.boundingBox())?.height, 28);
    await tool.press('Enter');
    await page.getByText(/Local tool output/u).waitFor();
    await tool.press('Enter');
    await draft.fill('Preserve this draft');
    for (const mode of ['dark', 'light', 'narrow']) {
      if (mode === 'light') {
        await button('布局设置').click();
        await page.getByRole('tab', { name: '浅色', exact: true }).click();
        await button('关闭').click();
      }
      if (mode === 'narrow') await page.setViewportSize({ width: 375, height: 667 });
      assert.equal(
        await page.locator('html').getAttribute('data-theme'),
        mode === 'dark' ? 'dark' : 'light',
      );
      assert.equal(await dock.evaluate((element) => element.scrollWidth - element.clientWidth), 0);
      const order = await dock
        .locator(':scope > :visible')
        .evaluateAll((children) => children.map((child) => child.tagName));
      assert.deepEqual(order, ['DETAILS', 'DIV', 'FORM', 'DIV']);
      const info = dock.getByRole('group', { name: '会话信息' });
      assert.equal((await info.boundingBox())?.height, 24);
      await info.getByRole('img', { name: '上下文用量未知' }).waitFor();
      assert.doesNotMatch(await info.innerText(), /%/u);
      assert.ok(
        ((await dock.getByRole('form', { name: '消息输入' }).boundingBox())?.height ?? 0) >= 88,
      );
      const timeline = await page.locator('[data-reading-viewport]').boundingBox();
      const controls = await dock.boundingBox();
      assert.ok(
        timeline &&
          controls &&
          timeline.height > 0 &&
          timeline.y + timeline.height <= controls.y + 1,
      );
      assert.equal(
        await page
          .locator('[data-reading-viewport]')
          .getByText('Review the fixture before continuing')
          .count(),
        0,
      );
      await capture(mode);
    }
    await approval.getByRole('button', { name: '拒绝' }).press('Enter');
    await page.getByText('审批已结束', { exact: true }).waitFor();
    assert.equal(await draft.inputValue(), 'Preserve this draft');
    await button('停止生成').click();
    await plan.waitFor({ state: 'detached' });
    await button('发送消息').waitFor();
    await draft.fill('Dock question');
    await button('发送消息').click();
    const question = dock.getByRole('region', { name: '提问', exact: true });
    await question.waitFor();
    const answer = question.getByRole('button', { name: '提交回答' });
    assert.equal(await answer.isDisabled(), true);
    const option = question.getByRole('radio', { name: 'Local', disabled: false });
    await option.waitFor();
    await option.press('Space');
    assert.ok(await option.isChecked());
    assert.equal(await answer.isDisabled(), true);
    await question
      .getByRole('textbox', { name: 'What should we check?' })
      .fill('Check the fixture');
    assert.ok(await answer.isEnabled());
    await answer.focus();
    await capture('question');
    await answer.press('Enter');
    await page.getByText('提问已结束', { exact: true }).waitFor();
    await button('定位第 1 轮').press('Enter');
    await button('停止生成').click();
    const log = await readFile(journal, 'utf8');
    assert.equal(log.match(/^native\/answered$/gmu)?.length, 1);
    assert.equal(log.match(/^native\/approval:decline$/gmu)?.length, 1);
    assert.equal(log.match(/^turn\/start$/gmu)?.length, 2);
    assert.deepEqual(errors, []);
  },
);

for (const width of [390, 960]) {
  test(`inspector keeps a covered result unread at ${width}px until revealed`, async (context) => {
    const { runtime, chromePage: page, piAgent } = await bootstrap(context, 'composer');
    await page.setViewportSize({ width: 1440, height: 900 });
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    await page.getByRole('combobox', { name: '新会话 Agent' }).click();
    await page.getByRole('option', { name: 'Pi', exact: true }).click();
    await page.getByRole('textbox', { name: '消息', exact: true }).fill('conformance wait');
    await page.getByRole('button', { name: '发送消息' }).click();
    const row = page.locator('[data-session-row] [aria-current="page"]');
    const running = row.locator('[data-session-activity]').filter({ hasText: '运行中' });
    const unread = row.locator('[data-session-unread][title="未读结果"]');
    await running.waitFor();
    await page.getByRole('button', { name: '检查器', exact: true }).click();
    const inspector = page.getByRole('complementary', { name: '检查器' });
    const viewport = page.locator('[data-reading-viewport]');
    await inspector.waitFor();
    await viewport.waitFor();
    await page.setViewportSize({ width, height: 800 });
    await viewport.waitFor({ state: 'hidden' });
    await writeFile(join(piAgent, 'conformance-continue'), '');
    const answer = viewport.getByText('fixture answer', { exact: true });
    await answer.waitFor({ state: 'attached' });
    await running.waitFor({ state: 'detached' });
    await unread.waitFor({ state: 'attached' });
    assert.equal(await answer.isVisible(), false);
    assert.ok(await inspector.isVisible());
    if (width === 390) {
      await inspector.getByRole('button', { name: '关闭' }).click();
      await inspector.waitFor({ state: 'detached' });
    } else {
      await page.getByRole('button', { name: '收起侧栏' }).click();
      assert.ok(await inspector.isVisible());
    }
    await answer.waitFor();
    await unread.waitFor({ state: 'detached' });
    assert.ok(
      await viewport.evaluate((node) => node.scrollHeight - node.scrollTop - node.clientHeight < 1),
    );
  });
}

test(
  'inspector reads only the active timeline and returns focus without writing',
  { timeout: 60_000 },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'composer');
    const screenshots = await mkdtemp(join(tmpdir(), 'omuvo-inspector-'));
    context.diagnostic('Inspector screenshots: ' + screenshots);
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.name));
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const toggle = button('检查器');
    const inspector = page.getByRole('complementary', { name: '检查器' });
    const changes = inspector.getByRole('tab', { name: '变更' });
    const tools = inspector.getByRole('tab', { name: '任务日志' });
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    const capture = async (name: string) => {
      await page
        .locator('html')
        .evaluate((element) => element.ownerDocument.fonts.ready.then(() => true));
      assert.equal(
        await page
          .locator('html')
          .evaluate((element) => element.scrollWidth <= element.clientWidth),
        true,
      );
      await page.screenshot({ path: join(screenshots, name + '.png'), animations: 'disabled' });
    };

    await page.setViewportSize({ width: 1440, height: 900 });
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    await button('Existing history').click();
    await page.getByRole('button', { name: '检查器', disabled: false }).waitFor();
    assert.equal(await toggle.getAttribute('aria-expanded'), 'false');
    assert.equal(await inspector.count(), 0);
    await toggle.press('Enter');
    await inspector.getByText('已加载的记录中没有变更。').waitFor();
    await tools.click();
    await inspector.getByText('已加载的记录中没有工具调用。').waitFor();
    await page.keyboard.press('Escape');
    await inspector.waitFor({ state: 'detached' });
    assert.ok(await toggle.evaluate((node) => node === node.ownerDocument.activeElement));
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^thread\/resume$|^turn\/start$/mu);

    await draft.fill('Inspect local output');
    await button('发送消息').click();
    await page.getByRole('button', { name: '停止生成', disabled: false }).waitFor();
    const reviews = button('查看变更');
    assert.equal(await reviews.count(), 2);
    const review = reviews.first();
    await draft.fill('Keep this draft');
    await review.press('Enter');
    await inspector.getByText('+local patch', { exact: true }).waitFor();
    assert.equal(await changes.getAttribute('aria-selected'), 'true');
    assert.equal(await toggle.getAttribute('aria-expanded'), 'true');
    const bounds = await inspector.boundingBox();
    assert.ok(bounds && bounds.x > 900 && bounds.x + bounds.width === 1440);
    await capture('dark');
    const file = inspector.getByRole('combobox', { name: '变更' });
    await file.click();
    const options = page.getByRole('listbox');
    await options.waitFor();
    assert.doesNotMatch(await options.innerText(), /src\/local\.ts|missing\.txt/u);
    await options.getByRole('option', { name: '2 · 变更', exact: true }).click();
    await inspector.getByText('未提供补丁内容。').waitFor();
    await tools.click();
    await changes.click();
    await inspector.getByText('未提供补丁内容。').waitFor();
    await file.press('Escape');
    await inspector.waitFor({ state: 'detached' });
    assert.ok(await review.evaluate((node) => node === node.ownerDocument.activeElement));

    await toggle.click();
    await tools.click();
    await inspector.getByText('失败', { exact: true }).waitFor();
    await inspector.getByText('退出码 7').waitFor();
    await inspector.getByText('Local error output', { exact: true }).waitFor();
    const logs = inspector.getByRole('combobox', { name: '任务日志' });
    await logs.click();
    await page.keyboard.press('Escape');
    await page.getByRole('listbox').waitFor({ state: 'hidden' });
    assert.ok(await inspector.isVisible());
    await logs.click();
    await page.getByRole('option', { name: /Truncated command/u }).click();
    await inspector.getByText('输出已截断', { exact: true }).waitFor();
    await inspector.getByText('已取消', { exact: true }).waitFor();
    assert.match(await inspector.innerText(), /Fixture log/u);
    assert.doesNotMatch(await inspector.innerText(), /hidden tail|退出码/u);
    await logs.click();
    await page.getByRole('option', { name: /Empty command/u }).click();
    await inspector.getByText('暂无输出').waitFor();
    await inspector.getByText('退出码 0').waitFor();
    assert.doesNotMatch(await inspector.innerText(), /输出已截断|已取消/u);
    await changes.click();
    await file.click();
    await page.getByRole('option', { name: '1 · 变更', exact: true }).click();
    await inspector.getByText('+local patch').waitFor();
    await tools.click();
    await inspector.getByText('暂无输出').waitFor();
    await changes.click();
    await inspector.getByText('+local patch').waitFor();
    await tools.click();
    await inspector.getByText('退出码 0').waitFor();
    await logs.click();
    await page.getByRole('option', { name: /Failed command/u }).click();
    await button('布局设置').click();
    const settings = page.getByRole('dialog', { name: '布局设置' });
    await settings.getByRole('tab', { name: '浅色' }).click();
    await settings.getByRole('button', { name: '关闭', exact: true }).click();
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'light');
    await capture('light');
    await page.setViewportSize({ width: 390, height: 800 });
    await page.getByRole('complementary', { name: '会话侧栏' }).waitFor({ state: 'hidden' });
    await inspector.getByText('Local error output', { exact: true }).waitFor();
    const narrow = await inspector.boundingBox();
    assert.ok(narrow && narrow.x >= 0 && narrow.width + narrow.x <= 390);
    await capture('narrow');
    await inspector.getByRole('button', { name: '关闭' }).click();
    assert.equal(await draft.inputValue(), 'Keep this draft');
    await page.setViewportSize({ width: 1440, height: 900 });
    await button('停止生成').click();
    await button('发送消息').waitFor();
    await review.click();
    await inspector.getByText('+local patch').waitFor();
    await tools.click();
    await logs.click();
    await page.getByRole('option', { name: /Truncated command/u }).click();
    await inspector.getByText('输出已截断', { exact: true }).waitFor();
    await button('Other history').click();
    await page.getByRole('heading', { name: 'Other history' }).waitFor();
    assert.equal(await inspector.count(), 0);
    await toggle.click();
    await inspector.getByText('已加载的记录中没有变更。').waitFor();
    await tools.click();
    await inspector.getByText('已加载的记录中没有工具调用。').waitFor();
    assert.doesNotMatch(await inspector.innerText(), /local patch|Local error output/u);
    await button('Existing history').click();
    await review.waitFor();
    assert.equal(await inspector.count(), 0);
    await toggle.click();
    await inspector.getByText('未提供补丁内容。').waitFor();
    await tools.click();
    await inspector.getByText('Local error output', { exact: true }).waitFor();
    assert.equal((await readFile(journal, 'utf8')).match(/^turn\/start$/gmu)?.length, 1);
    assert.deepEqual(errors, []);
  },
);

test(
  'controlled forms cancel without mutation and restore the invoking control',
  { timeout: 60_000 },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'composer');
    const screenshots = await mkdtemp(join(tmpdir(), 'omuvo-forms-'));
    context.diagnostic('Form screenshots: ' + screenshots);
    await page.setViewportSize({ width: 1440, height: 900 });
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const dialog = page.getByRole('dialog');
    const cancel = async (name: string) => {
      await page.keyboard.press('Escape');
      await dialog.waitFor({ state: 'detached' });
      assert.ok(await button(name).evaluate((node) => node === node.ownerDocument.activeElement));
    };
    await button('新建工作区').click();
    await dialog.getByLabel('工作区名称').fill('Cancel creation');
    await cancel('新建工作区');
    assert.equal(await button('Cancel creation 操作').count(), 0);
    await button('新建工作区').click();
    await dialog.getByLabel('工作区名称').fill('Inspector fixture');
    await button('创建工作区').click();
    await button('Inspector fixture 操作').click();
    await button('新建项目').click();
    await dialog.getByLabel('项目名称').fill('Local project');
    assert.ok(await button('创建项目').isDisabled());
    await page.screenshot({ path: join(screenshots, 'organization.png') });
    await cancel('Inspector fixture 操作');
    await button('Inspector fixture 操作').click();
    await button('在这里新建对话').click();
    await button('记忆').click();
    await button('新建记忆').click();
    await dialog.getByLabel('标题').fill('Unsent note');
    assert.ok(await button('保存到此工作区').isDisabled());
    await dialog.getByLabel('内容').fill('Local only');
    await page.screenshot({ path: join(screenshots, 'memory.png') });
    await button('取消').click();
    await dialog.getByText('此工作区还没有记忆。').waitFor();
    await cancel('记忆');
    await button('布局设置').click();
    await dialog.getByRole('tab', { name: '浅色' }).click();
    await page.screenshot({ path: join(screenshots, 'settings.png') });
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'hidden' });
    assert.ok(
      await button('布局设置').evaluate((node) => node === node.ownerDocument.activeElement),
    );
    await button('Existing history').click();
    const controls = button('当前 Agent 能力');
    await controls.click();
    const panel = page.getByRole('region', { name: '当前 Agent 能力' });
    await panel.getByText('已读取模型目录。').waitFor();
    await page.screenshot({ path: join(screenshots, 'agent.png') });
    await panel.getByRole('button', { name: '关闭' }).press('Escape');
    await panel.waitFor({ state: 'detached' });
    assert.ok(await controls.evaluate((node) => node === node.ownerDocument.activeElement));
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^turn\/start$/mu);
  },
);

test(
  'workbench inspects a Profile on demand and requires a fresh catalog for its model override',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'composer');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    const agent = page.getByRole('region', { name: '当前 Agent 能力', exact: true });
    const model = agent.getByRole('combobox', { name: '模型', exact: true });
    const effort = agent.getByRole('combobox', { name: '推理强度', exact: true });
    const actions = page.getByRole('region', { name: '斜杠操作', exact: true });
    const inspect = '检查当前 Agent';
    const nativeLog = () => readFile(journal, 'utf8');
    await button('Existing history').click();
    await page
      .locator('[data-model-status]')
      .filter({ hasText: '会话配置: fixture-configured' })
      .waitFor();
    await draft.press('/');
    await actions.getByText('本地操作', { exact: true }).waitFor();
    assert.doesNotMatch(await nativeLog(), /^model\/list$|^turn\/start$/mu);
    await actions.getByRole('button', { name: inspect, exact: true }).click();
    await agent.getByText('已读取模型目录。', { exact: true }).waitFor();
    await actions.getByText('当前 Profile 未提供可查阅的原生命令。').waitFor();
    await model.click();
    await page.getByRole('option', { name: 'Fixture Text', exact: true }).click();
    assert.equal(
      await page.locator('[data-model-status]').textContent(),
      '会话配置: fixture-configured',
    );
    await effort.click();
    await page.getByRole('option', { name: 'high', exact: true }).click();
    await draft.fill('Keep my explicit model and effort');

    await button('添加附件或 @ 引用').click();
    const chooser = page.waitForEvent('filechooser');
    await button('选择文件').click();
    await (await chooser).setFiles(fixtureImage);
    await page.getByText('所选模型不可发送图片。请更换模型或移除图片。').waitFor();
    assert.equal(await button('发送消息').isDisabled(), true);
    await button('移除附件 fixture.png').click();

    await button('Other history').click();
    await button('Existing history').click();
    await page.getByText(/模型或推理强度需要重新核对/u).waitFor();
    assert.equal(await button('发送消息').isDisabled(), true);
    assert.equal(await draft.inputValue(), 'Keep my explicit model and effort');
    assert.equal(await model.count(), 0);
    assert.equal((await nativeLog()).match(/^model\/list$/gmu)?.length, 1);
    await agent.getByRole('button', { name: inspect, exact: true }).click();
    await model.waitFor();
    assert.equal(
      await agent.locator('[data-selected-model]').getAttribute('data-selected-model'),
      'fixture-text',
    );
    assert.match(await model.innerText(), /Fixture Text/u);
    assert.equal(
      await agent.locator('[data-selected-effort]').getAttribute('data-selected-effort'),
      'high',
    );
    assert.match(await effort.innerText(), /high/u);

    await button('发送消息').click();
    await page.getByRole('article', { name: 'Codex' }).getByText('Fixture turn 1').waitFor();
    assert.match(await nativeLog(), /^native\/model:fixture-text:high$/mu);
    await page
      .locator('[data-model-status]')
      .filter({ hasText: '本轮模型: fixture-routed' })
      .waitFor();
    await button('停止生成').click();
    await page
      .locator('[data-model-status]')
      .filter({ hasText: '上轮模型: fixture-routed' })
      .waitFor();

    await button('新建会话').click();
    await page.getByRole('combobox', { name: '新会话 Agent' }).click();
    await page.getByRole('option', { name: 'Pi', exact: true }).click();
    assert.equal(await page.locator('[data-model-status]').count(), 0);
    await button('当前 Agent 能力').click();
    await agent.getByText('当前集成沿用原生模型配置。', { exact: true }).waitFor();
    assert.equal(await model.count(), 0);
    assert.equal((await nativeLog()).match(/^turn\/start$/gmu)?.length, 1);
  },
);

test(
  'workbench previews a local image and sends it only through the negotiated image action',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'composer');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    await button('Existing history').click();
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    await draft.fill('Describe my image');
    const selectImage = async () => {
      await button('添加附件或 @ 引用').click();
      const chooser = page.waitForEvent('filechooser');
      await button('选择文件').click();
      await (await chooser).setFiles(fixtureImage);
    };
    await selectImage();
    const preview = page.locator('[data-composer-attachment]');
    await preview.getByText('fixture.png', { exact: true }).click();
    await preview.getByRole('img', { name: 'fixture.png' }).waitFor();
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^turn\/start$/mu);
    await button('发送消息').click();
    await page.getByRole('article', { name: 'Codex' }).getByText('Fixture turn 1').waitFor();
    assert.match(await readFile(journal, 'utf8'), /^native\/image-accepted$/mu);
    await preview.waitFor({ state: 'detached' });

    await button('新建会话').click();
    await page.getByRole('combobox', { name: '新会话 Agent' }).click();
    await page.getByRole('option', { name: 'Pi', exact: true }).click();
    await draft.fill('Keep my Pi draft');
    await selectImage();
    await page
      .getByRole('alert')
      .getByText(/无法添加附件/u)
      .waitFor();
    assert.equal(await button('发送消息').isDisabled(), true);
    assert.equal(await draft.inputValue(), 'Keep my Pi draft');
    assert.equal(await preview.count(), 0);
  },
);

test(
  'workbench composes with IME and file references and restores a deferred draft explicitly',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'composer');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    const countStarts = async () =>
      (await readFile(journal, 'utf8')).match(/^turn\/start$/gmu)?.length ?? 0;
    await button('Existing history').click();
    await button('发送消息').waitFor();

    await draft.fill('approval');
    await draft.dispatchEvent('compositionstart');
    await draft.dispatchEvent('keydown', { key: 'Enter', bubbles: true });
    await draft.dispatchEvent('compositionend');
    assert.equal(await countStarts(), 0);

    await button('布局设置').click();
    await page
      .getByRole('tablist', { name: '发送快捷键' })
      .getByRole('tab', { name: /Ctrl\/⌘\+Enter/u })
      .click();
    await page.getByRole('dialog').getByRole('button', { name: '关闭', exact: true }).click();
    await draft.press('Enter');
    assert.equal(await draft.inputValue(), 'approval\n');
    assert.equal(await countStarts(), 0);
    await draft.fill('approval');
    await draft.press('Control+Enter');
    const approval = button('允许此次操作');
    await approval.waitFor();
    assert.equal(await countStarts(), 1);

    await draft.fill('Review this next');
    await button('添加附件或 @ 引用').click();
    const chooser = page.waitForEvent('filechooser');
    await button('选择文件').click();
    await (
      await chooser
    ).setFiles({
      name: 'review.txt',
      mimeType: 'text/plain',
      buffer: Buffer.from('only include this selected text'),
    });
    await page.getByText('review.txt', { exact: true }).click();
    await page.getByText('only include this selected text', { exact: false }).waitFor();
    await button('暂存草稿').click();
    assert.equal(await draft.inputValue(), '');
    await draft.fill('Newer unsent text');
    assert.equal(await button('恢复到空输入框').isDisabled(), true);
    await draft.clear();
    await button('Other history').click();
    assert.equal(await button('恢复到空输入框').count(), 0);
    await button('Existing history').click();
    await approval.waitFor();
    await approval.click();
    await approval.waitFor({ state: 'detached' });
    await button('停止生成').click();
    await button('发送消息').waitFor();
    assert.equal(await countStarts(), 1, 'the queued draft must not dispatch automatically');
    await button('恢复到空输入框').click();
    assert.equal(await draft.inputValue(), 'Review this next');
    await page.getByText('review.txt', { exact: true }).waitFor();
    await button('发送消息').click();
    await page.getByRole('article', { name: 'Codex' }).getByText('Fixture turn 2').waitFor();
    assert.equal(await countStarts(), 2);
    await button('停止生成').click();
    await button('发送消息').waitFor();
    const userMessage = page.getByRole('article', { name: '你', exact: true }).filter({
      hasText: 'only include this selected text',
    });
    await userMessage.getByRole('button', { name: '编辑后重发' }).click();
    assert.match(await draft.inputValue(), /^Review this next/u);
    assert.match(await draft.inputValue(), /only include this selected text/u);
    assert.equal(await countStarts(), 2, 'editing history must not dispatch automatically');
  },
);

test(
  'workbench loads older records without losing the anchor and quotes a located message',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'reading');
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    await button('Existing history').click();
    const query = page.getByText('Reading query 9', { exact: true });
    await query.waitFor();
    assert.equal(await page.getByText('Unique archived answer', { exact: true }).count(), 0);
    const earlier = button('加载更早记录');
    await earlier.scrollIntoViewIfNeeded();
    const viewport = page.locator('[data-reading-viewport]');
    const top = () => viewport.evaluate((element) => element.getBoundingClientRect().top);
    const before = (await query.boundingBox())!.y - (await top());
    await earlier.click();
    const old = page.getByRole('article', { name: 'Codex' }).filter({
      has: page.getByText('Unique archived answer', { exact: true }),
    });
    await old.waitFor();
    const after = (await query.boundingBox())!.y - (await top());
    assert.ok(Math.abs(after - before) < 5, `history load moved the anchor: ${before} -> ${after}`);
    await old.getByRole('button', { name: '展开消息' }).waitFor();
    assert.equal(await page.getByText('Archived answer tail', { exact: true }).count(), 0);

    await button('查找消息').click();
    const search = page.getByRole('searchbox', { name: '查找消息' });
    await search.fill('archived answer tail');
    await search.press('Enter');
    await page.getByText('Archived answer tail', { exact: true }).waitFor();
    assert.equal(await page.locator('[data-located]').count(), 1);
    await old.locator('math').nth(1).waitFor();
    assert.equal(await old.locator('math').count(), 2);
    assert.equal(await old.locator('img').count(), 0);

    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    await draft.fill('My unsent comment');
    await old.getByRole('button', { name: '引用到草稿' }).click();
    assert.match(await draft.inputValue(), /^My unsent comment\n\n> Unique archived answer/u);
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^thread\/resume$|^turn\/start$/mu);
  },
);

test(
  'workbench retains loaded older records through a live window trim and cursor resume',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'reading');
    const socketUrl = new URL('/v1', runtime.ready.origin);
    socketUrl.protocol = 'ws:';
    const resumed = Promise.withResolvers<{ kind: 'resume' | 'snapshot'; deliver: () => void }>();
    const trimmed = new Set<string>();
    let client: WebSocketRoute | undefined;
    let server: WebSocketRoute | undefined;
    await page.routeWebSocket(socketUrl.href, (route) => {
      client = route;
      const connection = route.connectToServer();
      server = connection;
      let resumeRequestId: string | undefined;
      route.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (
          message.kind === 'request' &&
          message.method === 'Session.subscribe' &&
          message.params.cursor
        )
          resumeRequestId = message.requestId;
        connection.send(frame);
      });
      connection.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (message.kind === 'event' && message.event === 'Session.changed') {
          for (const change of message.data.changes) {
            if (change.kind === 'timeline_trimmed') {
              for (const itemId of change.itemIds) trimmed.add(itemId);
            }
          }
        }
        if (
          message.kind === 'response' &&
          message.requestId === resumeRequestId &&
          'result' in message &&
          'view' in message.result
        ) {
          resumed.resolve({ kind: message.result.view.kind, deliver: () => route.send(frame) });
          return;
        }
        route.send(frame);
      });
    });
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    await button('Existing history').click();
    const sessionId = new URL(page.url()).searchParams.get('session');
    assert.ok(sessionId);
    const query = page.getByText('Reading query 9', { exact: true });
    const firstLive = page.locator('[data-timeline-item]').filter({ has: query });
    const firstLiveId = await firstLive.getAttribute('data-timeline-item');
    assert.ok(firstLiveId);
    const older = page.getByText('Unique archived answer', { exact: true });
    assert.equal(await older.count(), 0);
    await button('加载更早记录').click();
    await older.waitFor();

    await page
      .getByRole('textbox', { name: '消息', exact: true })
      .fill('Advance the live history window');
    await button('发送消息').click();
    await page.getByText('History trim output 5', { exact: true }).waitFor();
    assert.ok(trimmed.has(firstLiveId), 'the Runtime must trim the former first live item');
    assert.equal(await older.count(), 1);
    assert.equal(await firstLive.count(), 1);

    assert.ok(client && server);
    await Promise.allSettled([
      client.close({ code: 1012, reason: 'fixture disconnect' }),
      server.close({ code: 1012, reason: 'fixture disconnect' }),
    ]);
    const resume = await resumed.promise;
    assert.equal((await page.locator('[data-reconnect-banner]').boundingBox())?.height, 32);
    assert.equal(resume.kind, 'resume');
    assert.equal(await older.count(), 1);
    assert.equal(await firstLive.count(), 1);
    resume.deliver();
    await page
      .locator('form[aria-label="消息输入"] button[aria-label="停止生成"]:enabled')
      .waitFor();
    assert.equal(new URL(page.url()).searchParams.get('session'), sessionId);
    assert.equal(await older.count(), 1);
    assert.equal(await firstLive.count(), 1);
    assert.equal((await readFile(journal, 'utf8')).match(/^turn\/start$/gmu)?.length, 1);
    await button('停止生成').click();
    await button('发送消息').waitFor();
  },
);

test(
  'workbench restores reading position and handles new output in an earlier item',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'scripted');
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const timeline = page.locator('[data-reading-viewport]');
    const existing = button('Existing history');
    const other = button('Other history');
    await existing.click();
    await page
      .getByRole('textbox', { name: '消息', exact: true })
      .fill('Reading position with approval');
    await button('发送消息').click();
    const output = page
      .getByRole('article', { name: 'Codex' })
      .getByText('Reading position paragraph 70', { exact: true });
    const tail = page.locator('[data-timeline-item]').last();
    await tail.getByText('Later reading position item', { exact: true }).waitFor();
    const readEarlier = () =>
      timeline.evaluate(async (viewport) => {
        viewport.scrollTop = Math.floor((viewport.scrollHeight - viewport.clientHeight) / 2);
        await new Promise<void>((resolve) =>
          viewport.ownerDocument.defaultView?.requestAnimationFrame(() =>
            viewport.ownerDocument.defaultView?.requestAnimationFrame(() => resolve()),
          ),
        );
        return viewport.scrollTop;
      });
    const distanceFromBottom = () =>
      timeline.evaluate(
        (viewport) => viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop,
      );
    const position = await readEarlier();
    assert.ok(position > 100);
    await other.click();
    await page.getByRole('heading', { name: 'Other history', exact: true }).waitFor();
    await existing.click();
    await output.waitFor();
    const returned = await timeline.evaluate((viewport) => viewport.scrollTop);
    assert.ok(Math.abs(returned - position) < 3, `expected ${position}, got ${returned}`);
    const jump = button('查看最新输出');
    assert.equal(await jump.count(), 0);
    await writeFile(`${journal}.paused-earlier-output`, '');
    await page.getByText('paused-earlier-output paragraph 12', { exact: true }).waitFor();
    await tail.getByText('Later reading position item', { exact: true }).waitFor();
    await jump.waitFor();
    assert.ok(Math.abs((await timeline.evaluate((viewport) => viewport.scrollTop)) - position) < 3);
    await jump.click();
    await jump.waitFor({ state: 'hidden' });
    await writeFile(`${journal}.following-earlier-output`, '');
    await page.getByText('following-earlier-output paragraph 12', { exact: true }).waitFor();
    assert.ok((await distanceFromBottom()) < 3, 'earlier output did not follow to the bottom');

    const beforeApproval = await readEarlier();
    await writeFile(`${journal}.activity-approval`, '');
    await jump.waitFor();
    const dock = page.getByRole('region', { name: '会话操作' });
    await dock.getByRole('region', { name: '权限审批' }).waitFor();
    assert.equal(await timeline.getByRole('region', { name: '权限审批' }).count(), 0);
    const duringApproval = await timeline.evaluate((viewport) => viewport.scrollTop);
    assert.ok(Math.abs(duringApproval - beforeApproval) < 3, 'new approval moved the reader');
    await jump.click();
    await jump.waitFor({ state: 'hidden' });
    await button('允许此次操作').waitFor();
    assert.ok((await distanceFromBottom()) < 3, 'jump did not reach the latest interaction');
  },
);

test(
  'workbench keeps invalid organization names available for correction',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page } = await bootstrap(context, 'scripted');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const dialog = page.getByRole('dialog');
    const longName = '研'.repeat(43);
    const workspace = '研'.repeat(42) + 'AB';
    await button('新建工作区').click();
    const workspaceName = dialog.getByLabel('工作区名称');
    await workspaceName.fill(longName);
    await dialog.getByRole('alert').filter({ hasText: '名称超过字节上限' }).waitFor();
    assert.equal(await button('创建工作区').isDisabled(), true);
    assert.equal(await workspaceName.inputValue(), longName);
    await workspaceName.fill(workspace);
    await workspaceName.press('Enter');

    await button(`${workspace} 操作`).click();
    await button('新建项目').click();
    const projectName = dialog.getByLabel('项目名称');
    await dialog
      .getByRole('group', { name: '项目文件夹' })
      .getByRole('radio', { name: '本机 · Runtime 当前目录' })
      .check();
    await projectName.fill('Project\nName');
    await dialog.getByRole('alert').filter({ hasText: '名称含有控制字符' }).waitFor();
    assert.equal(await button('创建项目').isDisabled(), true);
    assert.equal(await projectName.inputValue(), 'Project\nName');
    await projectName.fill('Project Name');
    await button('创建项目').click();
    await button('Project Name 操作').waitFor();
  },
);

test(
  'workbench protects group drafts and keeps removed group notes accessible',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page } = await bootstrap(context, 'scripted');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const dialog = page.getByRole('dialog');
    await button('新建工作区').click();
    await dialog.getByLabel('工作区名称').fill('Atlas');
    await button('创建工作区').click();
    await button('Atlas 操作').click();
    await button('在这里新建对话').click();

    await button('资料空间').click();
    await button('新建记忆').click();
    await dialog.getByLabel('标题').fill('Archive this note');
    await dialog.getByLabel('内容').fill('Keep the workspace note accessible.');
    await button('保存到此工作区').click();
    await dialog.getByRole('button', { name: '关闭', exact: true }).click();

    const composer = page.getByRole('textbox', { name: '消息', exact: true });
    await composer.fill('Do not lose this group draft');
    const openRemoval = async () => {
      await button('Atlas 操作').click();
      await button('移除工作区分组').click();
    };
    await openRemoval();
    assert.equal(await button('确认移除分组').isDisabled(), true);
    await dialog.getByRole('button', { name: '关闭', exact: true }).first().click();
    assert.equal(await composer.inputValue(), 'Do not lose this group draft');
    await composer.clear();
    await openRemoval();
    await button('确认移除分组').click();
    await button('Atlas 操作').waitFor({ state: 'detached' });
    await button('已移除分组的资料').click();
    await dialog
      .locator('summary')
      .filter({ hasText: /^Atlas$/u })
      .click();
    await dialog
      .locator('summary')
      .filter({ hasText: /^Archive this note$/u })
      .click();
    await dialog.getByText('Keep the workspace note accessible.', { exact: true }).waitFor();
  },
);

test(
  'workbench groups live sessions and keeps captured memory within its workspace',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page } = await bootstrap(context, 'scripted');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const dialog = page.getByRole('dialog');
    const close = () => dialog.getByRole('button', { name: '关闭', exact: true }).click();

    for (const name of ['Atlas', '个人']) {
      await button('新建工作区').click();
      await dialog.getByLabel('工作区名称').fill(name);
      await dialog.getByRole('button', { name: '创建工作区' }).click();
    }
    for (const name of ['Web', '服务端']) {
      await button('Atlas 操作').click();
      await button('新建项目').click();
      await dialog.getByLabel('项目名称').fill(name);
      const create = dialog.getByRole('button', { name: '创建项目' });
      assert.equal(await create.isDisabled(), true);
      await dialog
        .getByRole('group', { name: '项目文件夹' })
        .getByRole('radio', { name: '本机 · Runtime 当前目录' })
        .check();
      await create.click();
    }

    await button('Atlas 操作').click();
    await button('新建项目').click();
    await dialog.getByLabel('项目名称').fill('web');
    await dialog
      .getByRole('group', { name: '项目文件夹' })
      .getByRole('radio', { name: '本机 · Runtime 当前目录' })
      .check();
    assert.equal(await dialog.getByRole('button', { name: '创建项目' }).isDisabled(), true);
    await close();
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    await button('Web 操作').click();
    await button('在这里新建对话').click();
    await draft.fill('仅 Web 的草稿');
    await button('服务端 操作').click();
    await button('在这里新建对话').click();
    assert.equal(await draft.inputValue(), '');
    await button('Web 操作').click();
    await button('在这里新建对话').click();
    assert.equal(await draft.inputValue(), '仅 Web 的草稿');
    await button('Atlas 操作').click();
    await button('转为项目').click();
    await dialog.getByText('这个工作区包含子项目，无法直接转换。', { exact: true }).waitFor();
    await close();

    for (const [title, project] of [
      ['Existing history', 'Web'],
      ['Other history', '服务端'],
    ]) {
      await button(`移动会话：${title}`).click();
      await dialog
        .getByRole('group', { name: '目标位置' })
        .getByRole('radio', { name: `Atlas / ${project}`, exact: true })
        .check();
      await dialog.getByRole('button', { name: '移动', exact: true }).click();
    }
    await button('Existing history').click();
    await button('资料空间').click();
    await dialog.getByRole('button', { name: '新建记忆' }).click();
    await dialog.getByLabel('标题').fill('共享测试约定');
    await dialog.getByLabel('内容').fill('保留最后确认的事件序号。');
    await dialog.getByRole('button', { name: '保存到此工作区' }).click();
    await dialog.getByText('共享测试约定', { exact: true }).click();
    await dialog.getByRole('button', { name: '附加到这轮' }).click();
    await page.locator('[data-memory-control][data-attached="true"]').waitFor();
    await button('Other history').click();
    await page.locator('[data-memory-control][data-attached="false"]').waitFor();
    await button('资料空间').click();
    await dialog.getByText('共享测试约定', { exact: true }).waitFor();
    await close();
    await button('Existing history').click();
    await page.locator('[data-memory-control][data-attached="false"]').waitFor();

    await button('移动会话：Other history').click();
    await dialog
      .getByRole('group', { name: '目标位置' })
      .getByRole('radio', { name: '个人', exact: true })
      .check();
    await dialog.getByRole('button', { name: '移动', exact: true }).click();
    await button('Other history').click();
    await button('资料空间').click();
    await dialog.getByText('此工作区还没有记忆。', { exact: true }).waitFor();
    await dialog.getByRole('button', { name: '新建记忆' }).click();
    await dialog.getByLabel('标题').fill('旧工作区私人资料');
    await dialog.getByLabel('内容').fill('原始内容');
    await dialog.getByRole('button', { name: '保存到此工作区' }).click();
    await close();
    await button('个人 操作').click();
    await button('在这里新建对话').click();
    await draft.fill('转换之前的未发送草稿');
    await button('资料空间').click();
    await dialog.getByText('旧工作区私人资料', { exact: true }).click();
    await dialog.getByRole('button', { name: '附加到这轮' }).click();
    await page.locator('[data-memory-control][data-attached="true"]').waitFor();
    await button('Other history').click();
    await button('个人 操作').click();
    await button('转为项目').click();
    await dialog
      .getByRole('group', { name: '目标工作区' })
      .getByRole('radio', { name: 'Atlas', exact: true })
      .check();
    assert.equal(await dialog.getByRole('button', { name: '确认转为项目' }).isDisabled(), true);
    await dialog
      .getByRole('group', { name: '项目文件夹' })
      .getByRole('radio', { name: '本机 · Runtime 当前目录' })
      .check();
    await dialog.getByRole('button', { name: '确认转为项目' }).click();
    await page.locator('[data-group-toggle]').filter({ hasText: '个人' }).waitFor();
    await button('资料空间').click();
    await dialog.getByText('个人 · 原工作区归档', { exact: true }).click();
    assert.equal(await dialog.getByRole('button', { name: '附加到这轮' }).count(), 0);
    await close();
    assert.equal(
      await page
        .getByRole('heading', { level: 1 })
        .textContent()
        .then((text) => text?.includes('Other history')),
      true,
    );
    await button('个人 操作').click();
    await button('在这里新建对话').click();
    assert.equal(await draft.inputValue(), '转换之前的未发送草稿');
    await page.locator('[data-memory-control][data-attached="false"]').waitFor();
    await page.reload();
    await ready(page);
    assert.equal(await page.locator('[data-group-toggle]').count(), 0);

    const center = page.locator('[data-workbench-content]');
    const sidebar = page.getByRole('complementary', { name: '会话侧栏' });
    const expandSidebar = button('展开侧栏');
    const narrowViewport = { width: 390, height: 800 };
    for (const position of ['right', 'left']) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await button('布局设置').click();
      await dialog
        .getByRole('tablist', { name: '侧栏位置' })
        .getByRole('tab', { name: position === 'right' ? '右侧' : '左侧' })
        .click();
      await close();

      await page.setViewportSize(narrowViewport);
      await expandSidebar.waitFor();
      assert.equal((await center.boundingBox())?.width, narrowViewport.width);
      await expandSidebar.click();
      await sidebar.waitFor();
      const bounds = await sidebar.boundingBox();
      assert.ok(bounds);
      if (position === 'right') assert.equal(bounds.x + bounds.width, narrowViewport.width);
      else assert.equal(bounds.x, 44);

      await button('收起侧栏').click();
      await sidebar.waitFor({ state: 'hidden' });
      await expandSidebar.click();
      await button('PR 评审').click();
      await page.getByRole('heading', { name: 'PR 评审', exact: true }).waitFor();
      await button('对话').click();
      await expandSidebar.waitFor();
      assert.equal((await center.boundingBox())?.width, narrowViewport.width);
      await expandSidebar.click();
      await sidebar.waitFor();
      await button('关闭 会话侧栏').click({
        position: { x: position === 'right' ? 60 : 378, y: 200 },
      });
      await sidebar.waitFor({ state: 'hidden' });
    }
  },
);

test(
  'workbench preserves a new session draft and its attached memory after a rejected first turn',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page, journal } = await bootstrap(context, 'scripted');
    await open(page, runtime.ready.controlUrls[0]);
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const dialog = page.getByRole('dialog');
    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    const memory = page.locator('[data-memory-control]');
    const prompt = 'Retry the first workspace turn';
    const noteTitle = '重试验收约定';
    const noteText = '记住最后确认的事件序号。';

    await button('新建工作区').click();
    await dialog.getByLabel('工作区名称').fill('重试验证');
    await button('创建工作区').click();
    await button('重试验证 操作').click();
    await button('在这里新建对话').click();
    await draft.fill(prompt);
    await button('资料空间').click();
    await button('新建记忆').click();
    await dialog.getByLabel('标题').fill(noteTitle);
    await dialog.getByLabel('内容').fill(noteText);
    await button('保存到此工作区').click();
    await dialog.getByText(noteTitle, { exact: true }).click();
    await button('附加到这轮').click();
    assert.equal(await memory.getAttribute('data-attached'), 'true');

    const send = button('发送消息');
    await send.click();
    await page.getByRole('alert').waitFor();
    const sessionId = new URL(page.url()).searchParams.get('session');
    assert.ok(sessionId, 'Session.create did not select the new session');
    assert.equal(await draft.inputValue(), prompt);
    assert.equal(await memory.getAttribute('data-attached'), 'true');

    await send.click();
    await page.getByRole('article', { name: 'Codex' }).getByText('Fixture turn 1').waitFor();
    await page.locator('[data-memory-control][data-attached="false"]').waitFor();
    assert.equal(await draft.inputValue(), '');
    assert.equal(await page.getByRole('alert').count(), 0);
    assert.equal(new URL(page.url()).searchParams.get('session'), sessionId);

    const actions = (await readFile(journal, 'utf8')).trim().split('\n');
    assert.equal(actions.filter((action) => action === 'thread/start').length, 1);
    const prefix = 'native/memory-turn:';
    const payloads = actions
      .filter((action) => action.startsWith(prefix))
      .map((action) => JSON.parse(action.slice(prefix.length)) as string);
    assert.equal(payloads.length, 2);
    assert.equal(payloads[1], payloads[0]);
    assert.ok(payloads[0].startsWith(prompt + '\n\n'));
    assert.ok(payloads[0].includes(noteTitle));
    assert.ok(payloads[0].includes(noteText));
  },
);
