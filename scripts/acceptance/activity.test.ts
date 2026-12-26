import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import type { Page } from 'playwright-core';
import { bootstrap } from './fixture.ts';

async function startNew(page: Page, agent: string) {
  await page.getByRole('button', { name: '新建会话', exact: true }).click();
  await page.getByRole('combobox', { name: '新会话 Agent' }).click();
  await page.getByRole('option', { name: agent, exact: true }).click();
}

test(
  'Background activity across Codex, Claude Code and Pi preserves focus and drafts',
  { timeout: 60_000, skip: process.platform === 'win32' },
  async (context) => {
    const { desktopPage: page, journal, piAgent } = await bootstrap(context, 'activity');
    const input = page.getByRole('textbox', { name: '消息', exact: true });
    const submit = page.getByRole('button', { name: '发送消息' });
    const stop = page.getByRole('button', { name: '停止生成' });
    const rows = page.locator('[data-session-row]');
    const codex = rows.getByRole('button', { name: 'Existing history', exact: true });
    const rowByAgent = (label: string) =>
      rows.locator('[aria-pressed]').filter({
        has: page.locator('[data-session-agent]').and(page.getByText(label, { exact: true })),
      });
    const claude = rowByAgent('Claude Code');
    const pi = rowByAgent('Pi');

    await startNew(page, 'Claude Code');
    await input.fill('Prepare a Claude conversation');
    await submit.click();
    await page
      .getByRole('article', { name: 'Claude Code', exact: true })
      .getByText('new turn', { exact: true })
      .waitFor();
    await submit.waitFor();
    await claude.waitFor();

    await codex.click();
    await input.fill('activity approval');
    await submit.click();
    await stop.waitFor();

    await startNew(page, 'Pi');
    await input.fill('conformance wait');
    await submit.click();
    await stop.waitFor();
    await pi.locator('[data-session-activity]').filter({ hasText: '运行中' }).waitFor();

    await claude.click();
    const draft = 'Keep this unsent Claude draft';
    await input.fill(draft);
    await input.focus();
    await Promise.all([
      writeFile(`${journal}.activity-approval`, ''),
      writeFile(join(piAgent, 'conformance-continue'), ''),
    ]);

    await codex.locator('[data-session-activity]').filter({ hasText: '待批准' }).waitFor();
    await pi.locator('[data-session-unread][title="未读结果"]').waitFor();
    assert.equal(await claude.getAttribute('aria-current'), 'page');
    assert.equal(await input.inputValue(), draft);
    assert.equal(
      await input.evaluate((element) => element.ownerDocument.activeElement === element),
      true,
      'Background updates must leave keyboard focus in the Claude draft',
    );

    await page
      .getByRole('region', { name: '待处理', exact: true })
      .getByRole('button', { name: /Existing history/u })
      .click();
    const approve = page.getByRole('button', { name: '允许此次操作' });
    await approve.click();
    await approve.waitFor({ state: 'detached' });
    await codex.locator('[data-session-activity]').filter({ hasText: '待批准' }).waitFor({
      state: 'detached',
    });
    assert.match(await readFile(journal, 'utf8'), /^native\/approval:accept$/mu);

    await claude.click();
    await submit.waitFor();
    assert.equal(await input.inputValue(), draft);
    await pi.click();
    await page
      .getByRole('article', { name: 'Pi', exact: true })
      .getByText('fixture answer', { exact: true })
      .waitFor();
    await pi.locator('[data-session-unread]').waitFor({ state: 'detached' });
  },
);
