import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import type { Page } from 'playwright-core';
import { MAX_WORKBENCH_STATE_BYTES } from '@omuvo/protocol/v1';
import type { Message, WorkbenchState } from '@omuvo/protocol/v1';
import { defaultLayout, defaultSidebar } from '../../apps/web/src/workbenchPreferences.ts';
import { bootstrap, open, ready } from './fixture.ts';

function button(page: Page, name: string) {
  return page.getByRole('button', { name, exact: true });
}

function composer(page: Page) {
  return page.getByRole('textbox', { name: '消息', exact: true });
}

async function selectSession(page: Page, title: string) {
  await button(page, title).click();
  await page.getByRole('heading', { name: title, exact: true }).waitFor();
}

async function settings(page: Page) {
  await button(page, '布局设置').click();
  const dialog = page.getByRole('dialog', { name: '布局设置' });
  await dialog.waitFor();
  return dialog;
}

test(
  'oversized local workbench changes wait for recovery without sending invalid saves',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page } = await bootstrap(context, 'composer');
    let invalidSaves = 0;
    let seed: WorkbenchState | undefined;
    let stored: WorkbenchState | undefined;
    await page.routeWebSocket(/^ws:\/\/127\.0\.0\.1:[0-9]+\/v1$/u, (socket) => {
      const server = socket.connectToServer();
      let seeded = false;
      const saveRequests = new Set<string>();
      socket.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (message.kind === 'request' && message.method === 'Workbench.save') {
          if (seeded) return;
          saveRequests.add(message.requestId);
          if (seed) {
            message.params.state = seed;
            seed = undefined;
            seeded = true;
            server.send(JSON.stringify(message));
            return;
          }
          if (
            message.params.state &&
            Buffer.byteLength(JSON.stringify(message.params.state)) > MAX_WORKBENCH_STATE_BYTES
          )
            invalidSaves++;
        }
        server.send(frame);
      });
      server.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (
          message.kind === 'response' &&
          saveRequests.delete(message.requestId) &&
          'result' in message &&
          'revision' in message.result
        )
          stored = message.result.state;
        socket.send(frame);
      });
    });
    await open(page, runtime.ready.controlUrls[0]);
    await selectSession(page, 'Existing history');
    const sessionId = new URL(page.url()).searchParams.get('session');
    assert.ok(sessionId);
    const groupName = 'Budget recovery group';
    const draft = { sessionId, text: '' };
    const state: WorkbenchState = {
      workspaces: [
        {
          id: 'fixture-budget',
          name: 'Stored groups',
          projects: Array.from({ length: 108 }, (_, index) => ({
            id: `budget-project-${index}`.padEnd(127, 'x'),
            name: `Project ${index}`.padEnd(126, 'x'),
          })),
        },
      ],
      assignments: [],
      positions: [],
      layout: { ...defaultLayout, ...defaultSidebar, sendShortcut: 'enter' },
      lastSessionId: sessionId,
      drafts: [draft],
    };
    const budget = MAX_WORKBENCH_STATE_BYTES - Buffer.byteLength(JSON.stringify(state)) - 35;
    assert.ok(budget > 0 && budget < 8192);
    draft.text = 'x'.repeat(budget);
    seed = state;
    const initial = await settings(page);
    await button(page, '开启工作台接续').click();
    await initial.getByText('工作台接续已开启', { exact: true }).waitFor();
    assert.equal(stored?.drafts?.length, 1);
    await page.reload({ waitUntil: 'domcontentloaded' });
    await ready(page);
    await page.getByText('Stored groups', { exact: true }).waitFor();

    await button(page, '新建工作区').click();
    const newGroup = page.getByRole('dialog', { name: '新建工作区' });
    await newGroup.getByRole('textbox', { name: '工作区名称', exact: true }).fill(groupName);
    await newGroup.getByRole('textbox').press('Enter');
    await page.getByText(groupName, { exact: true }).waitFor();
    const dialog = await settings(page);
    const capacity = dialog.getByRole('alert').filter({ hasText: '超过 32 KiB' });
    await capacity.waitFor();
    await delay(800);
    assert.equal(invalidSaves, 0);
    assert.equal(stored?.workspaces.length, 1);

    await button(page, '删除此保存项').click();
    await capacity.waitFor({ state: 'detached' });
    const deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      if (stored?.workspaces.some(({ name }) => name === groupName)) {
        assert.deepEqual(stored.drafts, []);
        assert.equal(invalidSaves, 0);
        return;
      }
      await delay(50);
    }
    assert.fail('The waiting local groups did not resume saving after reducing storage');
  },
);

test(
  'an explicit URL restores an older reading position after the conversation has mounted',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: page } = await bootstrap(context, 'reading');
    const savedAnchor = Promise.withResolvers<void>();
    const delayedRead = Promise.withResolvers<() => void>();
    let expectedAnchor: string | null = null;
    let delayRead = false;
    await page.routeWebSocket(/^ws:\/\/127\.0\.0\.1:[0-9]+\/v1$/u, (socket) => {
      const server = socket.connectToServer();
      let deferredRead: string | undefined;
      socket.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (delayRead && message.kind === 'request' && message.method === 'Workbench.read') {
          delayRead = false;
          deferredRead = message.requestId;
        }
        server.send(frame);
      });
      server.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (message.kind === 'response' && message.requestId === deferredRead) {
          deferredRead = undefined;
          delayedRead.resolve(() => socket.send(frame));
          return;
        }
        if (
          expectedAnchor &&
          message.kind === 'response' &&
          'result' in message &&
          'revision' in message.result &&
          message.result.state?.positions.some(({ itemId }) => itemId === expectedAnchor)
        )
          savedAnchor.resolve();
        socket.send(frame);
      });
    });
    await open(page, runtime.ready.controlUrls[0]);
    await page.bringToFront();
    await selectSession(page, 'Existing history');
    const dialog = await settings(page);
    await button(page, '开启工作台接续').click();
    await dialog.getByText('工作台接续已开启', { exact: true }).waitFor();
    await dialog.getByRole('button', { name: '关闭', exact: true }).click();

    await button(page, '加载更早记录').click();
    const old = page.locator('[data-timeline-item]').filter({
      has: page.getByText('Reading query 0', { exact: true }),
    });
    expectedAnchor = await old.getAttribute('data-timeline-item');
    assert.ok(expectedAnchor);
    await old.evaluate((item) => {
      const viewport = item.closest('[data-reading-viewport]')!;
      viewport.scrollTop +=
        item.getBoundingClientRect().top - viewport.getBoundingClientRect().top + 6;
    });
    await Promise.race([
      savedAnchor.promise,
      delay(7000, undefined, { ref: false }).then(() =>
        assert.fail('Reading position was not saved'),
      ),
    ]);

    delayRead = true;
    assert.ok(new URL(page.url()).searchParams.get('session'));
    await page.reload({ waitUntil: 'domcontentloaded' });
    await ready(page);
    const release = await Promise.race([
      delayedRead.promise,
      delay(5000, undefined, { ref: false }).then(() =>
        assert.fail('Workbench read was not delayed'),
      ),
    ]);
    await page.getByText('Reading query 24', { exact: true }).waitFor();
    assert.equal(await old.count(), 0);
    release();
    await old.waitFor();
    const deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      const offset = await old.evaluate(
        (item) =>
          item.getBoundingClientRect().top -
          item.closest('[data-reading-viewport]')!.getBoundingClientRect().top,
      );
      if (Math.abs(offset + 6) < 5) return;
      await delay(25);
    }
    assert.fail('The restored item did not return to its saved viewport offset');
  },
);

test(
  'Web and desktop share opted-in settings and explicit text drafts without moving active views',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const {
      runtime,
      chromePage: web,
      desktopPage: desktop,
      journal,
    } = await bootstrap(context, 'composer');
    const controlUrl = runtime.ready.controlUrls[0];
    await open(web, controlUrl);
    await selectSession(desktop, 'Other history');
    await composer(desktop).fill('Unsent in the desktop');
    await selectSession(web, 'Existing history');
    await composer(web).fill('Explicitly saved by Web');

    let dialog = await settings(web);
    await dialog.getByText('工作台接续已关闭', { exact: true }).waitFor();
    await dialog
      .getByRole('tablist', { name: '侧栏位置', exact: true })
      .getByRole('tab', { name: '右侧', exact: true })
      .click();
    await button(web, '开启工作台接续').click();
    await dialog.getByText('工作台接续已开启', { exact: true }).waitFor();
    await button(web, '允许手动保存文本草稿').click();
    await button(web, '保存当前文本').click();
    await button(web, '填入已保存文本').waitFor();
    assert.equal(await button(web, '填入已保存文本').isDisabled(), true);

    dialog = await settings(desktop);
    await button(desktop, '刷新设置').click();
    await dialog.getByText('工作台接续已开启', { exact: true }).waitFor();
    assert.equal(
      await dialog
        .getByRole('tablist', { name: '侧栏位置', exact: true })
        .getByRole('tab', { name: '右侧', exact: true })
        .getAttribute('aria-selected'),
      'true',
    );
    await dialog.getByRole('button', { name: '关闭', exact: true }).click();
    await desktop.getByRole('heading', { name: 'Other history', exact: true }).waitFor();
    assert.equal(await composer(desktop).inputValue(), 'Unsent in the desktop');

    await web.reload({ waitUntil: 'domcontentloaded' });
    await ready(web);
    await web.getByRole('heading', { name: 'Existing history', exact: true }).waitFor();
    assert.equal(await composer(web).inputValue(), '');
    dialog = await settings(web);
    await button(web, '填入已保存文本').click();
    await dialog.getByRole('button', { name: '关闭', exact: true }).click();
    assert.equal(await composer(web).inputValue(), 'Explicitly saved by Web');
    assert.doesNotMatch(await readFile(journal, 'utf8'), /^turn\/start$/mu);

    dialog = await settings(web);
    await button(web, '关闭并清除已保存设置').click();
    await button(web, '确认清除').click();
    await dialog.getByText('工作台接续已关闭', { exact: true }).waitFor();
    assert.equal(await button(web, '填入已保存文本').count(), 0);
    dialog = await settings(desktop);
    await button(desktop, '刷新设置').click();
    await dialog.getByText('工作台接续已关闭', { exact: true }).waitFor();
    await dialog.getByRole('button', { name: '关闭', exact: true }).click();
    assert.equal(await composer(desktop).inputValue(), 'Unsent in the desktop');
  },
);

test(
  'a conflict allows clearing with a new confirmation after the Runtime revision changes',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage: web, desktopPage: desktop } = await bootstrap(context, 'composer');
    const heldSave = Promise.withResolvers<() => void>();
    let hold = false;
    await web.routeWebSocket(/^ws:\/\/127\.0\.0\.1:[0-9]+\/v1$/u, (socket) => {
      const server = socket.connectToServer();
      socket.onMessage((frame) => {
        const message = JSON.parse(frame.toString()) as Message;
        if (hold && message.kind === 'request' && message.method === 'Workbench.save') {
          hold = false;
          heldSave.resolve(() => server.send(frame));
        } else {
          server.send(frame);
        }
      });
    });
    await open(web, runtime.ready.controlUrls[0]);
    await selectSession(web, 'Existing history');
    await composer(web).fill('Keep unsent text during a settings conflict');
    const webDialog = await settings(web);
    await button(web, '开启工作台接续').click();
    await webDialog.getByText('工作台接续已开启', { exact: true }).waitFor();
    const desktopDialog = await settings(desktop);
    await button(desktop, '刷新设置').click();
    await desktopDialog.getByText('工作台接续已开启', { exact: true }).waitFor();

    hold = true;
    await webDialog
      .getByRole('tablist', { name: '侧栏位置', exact: true })
      .getByRole('tab', { name: '右侧', exact: true })
      .click();
    const release = await Promise.race([
      heldSave.promise,
      delay(7000, undefined, { ref: false }).then(() => assert.fail('Save was never issued')),
    ]);
    await button(desktop, '允许手动保存文本草稿').click();
    await button(desktop, '关闭并删除已保存草稿').waitFor();
    release();
    await webDialog
      .getByRole('alert')
      .getByText(/运行层设置已有更新/u)
      .waitFor();
    await button(web, '关闭并清除已保存设置').click();
    await button(web, '确认清除').waitFor();

    await button(desktop, '关闭并删除已保存草稿').click();
    await button(desktop, '确认清除').click();
    await button(desktop, '允许手动保存文本草稿').waitFor();
    await button(web, '刷新设置').click();
    await webDialog.getByText('工作台接续已开启', { exact: true }).waitFor();
    await button(web, '确认清除').waitFor({ state: 'detached' });
    await button(web, '关闭并清除已保存设置').click();
    await button(web, '确认清除').click();
    await webDialog.getByText('工作台接续已关闭', { exact: true }).waitFor();
    await webDialog.getByRole('button', { name: '关闭', exact: true }).click();
    assert.equal(await composer(web).inputValue(), 'Keep unsent text during a settings conflict');
  },
);
