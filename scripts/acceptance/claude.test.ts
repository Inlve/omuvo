import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import type { Page } from 'playwright-core';
import { bootstrap, open, ready } from './fixture.ts';

async function send(page: Page, text: string, expectedTurns: number) {
  const input = page.getByRole('textbox', { name: '消息', exact: true });
  const submit = page.getByRole('button', { name: '发送消息' });
  const answers = page.getByRole('article', { name: 'Claude Code', exact: true });
  await input.fill(text);
  await submit.click();
  const answer = answers.nth(expectedTurns - 1).locator('.markdown');
  await answer.locator(':scope > *').first().waitFor({ timeout: 60_000 });
  await submit.waitFor({ timeout: 60_000 });
  await page.locator('.composer textarea:placeholder-shown').waitFor();
  assert.ok((await answer.innerText()).trim().length);
  assert.equal(await answers.count(), expectedTurns);
  assert.equal(await page.locator('.message-error').count(), 0);
  assert.equal(await page.locator('.agent-select').count(), 0);
  assert.equal(await input.inputValue(), '');
}

async function transcript(home: string) {
  const directory = join(home, 'projects');
  const files = (await readdir(directory, { recursive: true })).filter((file) =>
    /(?:^|[/\\])[0-9a-f-]{36}\.jsonl$/u.test(file),
  );
  assert.equal(files.length, 1, 'Claude must keep using one native session');
  return join(directory, files[0]);
}

test(
  'native Claude history survives client changes and a Runtime restart alongside Codex',
  { timeout: 165_000, skip: process.platform === 'win32' },
  async (context) => {
    const { chromePage, desktopPage, restart, journal, claudeHome } = await bootstrap(
      context,
      'claude',
    );
    const firstPrompt = '分析意图：请帮我总结文档。';
    const secondPrompt = '分析意图：我想知道时间。';
    const picker = desktopPage.getByRole('combobox', { name: '新会话 Agent' });
    await picker.waitFor();
    assert.equal(await picker.inputValue(), 'codex');
    await picker.selectOption({ label: 'Claude Code' });
    await send(desktopPage, firstPrompt, 1);
    const publicId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(publicId);
    const original = await transcript(claudeHome);
    await desktopPage.reload();
    await ready(desktopPage);
    await desktopPage.getByRole('article', { name: 'Claude Code' }).waitFor();
    await desktopPage.getByRole('button', { name: 'Existing history', exact: true }).click();
    await desktopPage.locator('.composer .provider').filter({ hasText: 'Codex' }).waitFor();

    const next = await restart();
    let deltas = 0;
    chromePage.on('websocket', (socket) => {
      socket.on('framereceived', ({ payload }) => {
        if (payload.toString().includes('"kind":"item_text_appended"')) deltas++;
      });
    });
    await open(chromePage, next.ready.controlUrls[0]);
    const row = chromePage.locator('.organization-row').filter({ hasText: firstPrompt });
    await row.getByRole('button').first().click();
    await chromePage.getByRole('article', { name: 'Claude Code' }).waitFor();
    await chromePage
      .getByRole('article', { name: '你' })
      .getByText(firstPrompt, { exact: true })
      .waitFor();
    assert.equal(new URL(chromePage.url()).searchParams.get('session'), publicId);
    await send(chromePage, secondPrompt, 2);
    assert.ok(deltas > 0, 'Claude text must stream through the shared client');
    assert.equal(await transcript(claudeHome), original);
    assert.equal(await chromePage.getByRole('article', { name: '你', exact: true }).count(), 2);
    const history = await readFile(original, 'utf8');
    for (const prompt of [firstPrompt, secondPrompt]) assert.ok(history.includes(prompt));
    assert.doesNotMatch(
      await readFile(journal, 'utf8'),
      /thread\/start|turn\/start|thread\/resume/u,
    );
  },
);
