import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import test from 'node:test';
import { bootstrap, open, ready } from './fixture.ts';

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
    const viewport = page.locator('.conversation');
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
    await old.locator('math').waitFor();
    assert.equal(await old.locator('img').count(), 0);

    const draft = page.getByRole('textbox', { name: '消息', exact: true });
    await draft.fill('My unsent comment');
    await old.getByRole('button', { name: '引用到草稿' }).click();
    assert.match(await draft.inputValue(), /^My unsent comment\n\n> Unique archived answer/u);
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^thread\/resume$|^turn\/start$/mu);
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
    const timeline = page.locator('.conversation');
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
    const duringApproval = await timeline.evaluate((viewport) => viewport.scrollTop);
    assert.ok(Math.abs(duringApproval - beforeApproval) < 3, 'new approval moved the reader');
    await jump.click();
    await jump.waitFor({ state: 'hidden' });
    await button('允许此次操作').waitFor();
    assert.ok((await distanceFromBottom()) < 3, 'jump did not reach the latest interaction');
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
      await dialog.getByLabel('项目文件夹').selectOption('local');
      await create.click();
    }

    await button('Atlas 操作').click();
    await button('新建项目').click();
    await dialog.getByLabel('项目名称').fill('web');
    await dialog.getByLabel('项目文件夹').selectOption('local');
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
      await dialog.getByLabel('目标位置').selectOption({ label: `Atlas / ${project}` });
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
    await page.locator('.composer-memory[data-attached="true"]').waitFor();
    await button('Other history').click();
    await page.locator('.composer-memory[data-attached="false"]').waitFor();
    await button('资料空间').click();
    await dialog.getByText('共享测试约定', { exact: true }).waitFor();
    await close();
    await button('Existing history').click();
    await page.locator('.composer-memory[data-attached="false"]').waitFor();

    await button('移动会话：Other history').click();
    await dialog.getByLabel('目标位置').selectOption({ label: '个人' });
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
    await page.locator('.composer-memory[data-attached="true"]').waitFor();
    await button('Other history').click();
    await button('个人 操作').click();
    await button('转为项目').click();
    await dialog.getByLabel('目标工作区').selectOption({ label: 'Atlas' });
    assert.equal(await dialog.getByRole('button', { name: '确认转为项目' }).isDisabled(), true);
    await dialog.getByLabel('项目文件夹').selectOption('local');
    await dialog.getByRole('button', { name: '确认转为项目' }).click();
    await page.locator('.organization-branch').filter({ hasText: '个人' }).waitFor();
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
    await page.locator('.composer-memory[data-attached="false"]').waitFor();
    await page.reload();
    await ready(page);
    assert.equal(await page.locator('.organization-branch').count(), 0);

    const center = page.locator('.workbench-center');
    const sidebar = page.getByRole('complementary', { name: '会话侧栏' });
    const expandSidebar = button('展开侧栏');
    const narrowViewport = { width: 390, height: 800 };
    for (const position of ['right', 'left']) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await button('布局设置').click();
      await dialog.getByLabel('侧栏位置').selectOption(position);
      await close();

      await page.setViewportSize(narrowViewport);
      await expandSidebar.waitFor();
      assert.equal((await center.boundingBox())?.width, narrowViewport.width);
      await expandSidebar.click();
      await sidebar.waitFor();
      const bounds = await sidebar.boundingBox();
      assert.ok(bounds);
      if (position === 'right') assert.equal(bounds.x + bounds.width, narrowViewport.width);
      else assert.equal(bounds.x, 48);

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
    const memory = page.locator('.composer-memory');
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
    await page.locator('.composer-memory[data-attached="false"]').waitFor();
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
