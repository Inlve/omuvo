import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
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

async function printPids(journal: string) {
  const entries = (await readFile(journal, 'utf8')).trim().split('\n');
  assert.ok(entries.every((entry) => /^[1-9][0-9]*$/u.test(entry)));
  return entries.map(Number);
}

function alive(pid: number) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ESRCH') return false;
    throw error;
  }
}

async function waitForExit(pid: number) {
  const deadline = Date.now() + 5_000;
  while (alive(pid) && Date.now() < deadline) await delay(25);
  assert.equal(alive(pid), false, 'Runtime shutdown must leave no Claude print process');
}

test(
  'Claude reuses its native process before restart and resumes its history afterward',
  { timeout: 230_000, skip: process.platform === 'win32' },
  async (context) => {
    const { chromePage, desktopPage, restart, journal, claudeHome, claudePids } = await bootstrap(
      context,
      'claude',
    );
    const firstPrompt = '分析意图：请帮我总结文档。';
    const secondPrompt = '分析意图：我想知道时间。';
    const thirdPrompt = '分析意图：我想整理旅行计划。';
    const picker = desktopPage.getByRole('combobox', { name: '新会话 Agent' });
    await picker.waitFor();
    assert.equal(await picker.inputValue(), 'codex');
    await picker.selectOption({ label: 'Claude Code' });
    await send(desktopPage, firstPrompt, 1);
    const publicId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(publicId);
    const original = await transcript(claudeHome);
    const [firstPid, ...otherPids] = await printPids(claudePids);
    assert.deepEqual(otherPids, []);
    assert.equal(alive(firstPid), true);
    await desktopPage.reload();
    await ready(desktopPage);
    await desktopPage.getByRole('article', { name: 'Claude Code' }).waitFor();
    await desktopPage.locator('.composer .provider').filter({ hasText: 'Claude Code' }).waitFor();
    assert.equal(new URL(desktopPage.url()).searchParams.get('session'), publicId);
    await send(desktopPage, secondPrompt, 2);
    assert.deepEqual(await printPids(claudePids), [firstPid]);
    assert.equal(alive(firstPid), true);
    assert.equal(await transcript(claudeHome), original);
    await desktopPage.getByRole('button', { name: 'Existing history', exact: true }).click();
    await desktopPage.locator('.composer .provider').filter({ hasText: 'Codex' }).waitFor();

    const next = await restart();
    await waitForExit(firstPid);
    let deltas = 0;
    chromePage.on('websocket', (socket) => {
      socket.on('framereceived', ({ payload }) => {
        if (payload.toString().includes('"kind":"item_text_appended"')) deltas++;
      });
    });
    await open(chromePage, next.ready.controlUrls[0]);
    const row = chromePage.locator('.organization-row').filter({ hasText: firstPrompt });
    await row.getByRole('button').first().click();
    await chromePage.locator('.composer .provider').filter({ hasText: 'Claude Code' }).waitFor();
    for (const prompt of [firstPrompt, secondPrompt]) {
      await chromePage
        .getByRole('article', { name: '你' })
        .getByText(prompt, { exact: true })
        .waitFor();
    }
    assert.equal(new URL(chromePage.url()).searchParams.get('session'), publicId);
    await send(chromePage, thirdPrompt, 3);
    assert.ok(deltas > 0, 'Claude text must stream through the shared client');
    const respawned = await printPids(claudePids);
    assert.equal(respawned.length, 2);
    assert.equal(respawned[0], firstPid);
    const nextPid = respawned[1];
    assert.notEqual(nextPid, firstPid);
    assert.equal(alive(nextPid), true);
    assert.equal(await transcript(claudeHome), original);
    assert.equal(await chromePage.getByRole('article', { name: '你', exact: true }).count(), 3);
    const history = await readFile(original, 'utf8');
    let previous = -1;
    for (const prompt of [firstPrompt, secondPrompt, thirdPrompt]) {
      const offset = history.indexOf(prompt);
      assert.ok(offset > previous, 'Expected all three prompts in native transcript order');
      previous = offset;
    }
    assert.doesNotMatch(
      await readFile(journal, 'utf8'),
      /thread\/start|turn\/start|thread\/resume/u,
    );
    await next.stop();
    await waitForExit(nextPid);
  },
);
