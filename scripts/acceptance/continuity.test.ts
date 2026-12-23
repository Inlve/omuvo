import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import type { Page } from 'playwright-core';
import type { Message } from '../../packages/protocol/src/v1.ts';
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
    await dialog.getByRole('combobox', { name: '侧栏位置', exact: true }).selectOption('right');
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
      await dialog.getByRole('combobox', { name: '侧栏位置', exact: true }).inputValue(),
      'right',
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
    await webDialog.getByRole('combobox', { name: '侧栏位置', exact: true }).selectOption('right');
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
