import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import type { Page } from 'playwright-core';
import { installClaudeFixture } from './claude-model.ts';
import { assertDefaultAgent, bootstrap, open, ready } from './fixture.ts';
import { alive, readPids, waitForExit } from './native-process.ts';

async function send(page: Page, text: string, expectedTurns: number) {
  const input = page.getByRole('textbox', { name: '消息', exact: true });
  const submit = page.getByRole('button', { name: '发送消息' });
  const answers = page.getByRole('article', { name: 'Claude Code', exact: true });
  await input.fill(text);
  await submit.click();
  const answer = answers.nth(expectedTurns - 1).locator('.markdown');
  await answer.locator(':scope > *').first().waitFor({ timeout: 60_000 });
  await submit.waitFor({ timeout: 60_000 });
  await page.locator('form[aria-label="消息输入"] textarea:placeholder-shown').waitFor();
  assert.ok((await answer.innerText()).trim().length);
  assert.equal(await answers.count(), expectedTurns);
  assert.equal(await page.locator('.message-error').count(), 0);
  assert.equal(await page.getByRole('combobox', { name: '新会话 Agent' }).count(), 0);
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
    await assertDefaultAgent(picker);
    assert.equal(
      await desktopPage
        .locator('[data-session-agent-name]')
        .getAttribute('data-session-agent-name'),
      'codex',
    );
    await picker.click();
    await desktopPage.getByRole('option', { name: 'Claude Code', exact: true }).click();
    await picker.getByText('Claude Code', { exact: true }).waitFor();
    await send(desktopPage, firstPrompt, 1);
    await desktopPage
      .locator('[data-model-status]')
      .filter({ hasText: '上轮模型: claude-sonnet-4-5' })
      .waitFor();
    const publicId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(publicId);
    const original = await transcript(claudeHome);
    const [firstPid, ...otherPids] = await readPids(claudePids);
    assert.deepEqual(otherPids, []);
    assert.equal(alive(firstPid), true);
    await desktopPage.reload();
    await ready(desktopPage);
    await desktopPage.getByRole('article', { name: 'Claude Code' }).waitFor();
    await desktopPage
      .locator('[data-session-agent-name]')
      .filter({ hasText: 'Claude Code' })
      .waitFor();
    assert.equal(new URL(desktopPage.url()).searchParams.get('session'), publicId);
    await send(desktopPage, secondPrompt, 2);
    assert.deepEqual(await readPids(claudePids), [firstPid]);
    assert.equal(alive(firstPid), true);
    assert.equal(await transcript(claudeHome), original);
    await desktopPage.getByRole('button', { name: 'Existing history', exact: true }).click();
    await desktopPage.locator('[data-session-agent-name]').filter({ hasText: 'Codex' }).waitFor();

    const next = await restart();
    await waitForExit(firstPid);
    let deltas = 0;
    chromePage.on('websocket', (socket) => {
      socket.on('framereceived', ({ payload }) => {
        if (payload.toString().includes('"kind":"item_text_appended"')) deltas++;
      });
    });
    await open(chromePage, next.ready.controlUrls[0]);
    const row = chromePage.locator('[data-session-row]').filter({ hasText: firstPrompt });
    await row.getByRole('button').first().click();
    await chromePage
      .locator('[data-session-agent-name]')
      .filter({ hasText: 'Claude Code' })
      .waitFor();
    await chromePage
      .locator('[data-model-status]')
      .filter({ hasText: '上轮模型: claude-sonnet-4-5' })
      .waitFor();
    for (const prompt of [firstPrompt, secondPrompt]) {
      await chromePage
        .getByRole('article', { name: '你' })
        .getByText(prompt, { exact: true })
        .waitFor();
    }
    assert.equal(new URL(chromePage.url()).searchParams.get('session'), publicId);
    await send(chromePage, thirdPrompt, 3);
    assert.ok(deltas > 0, 'Claude text must stream through the shared client');
    const respawned = await readPids(claudePids);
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

test(
  'Claude resumes the same native history after its idle process is released',
  { timeout: 120_000, skip: process.platform === 'win32' },
  async (context) => {
    const { desktopPage, claudeHome, claudePids } = await bootstrap(context, 'claude');
    const firstPrompt = '分析意图：请帮我总结文档。';
    const nextPrompt = '分析意图：我想知道时间。';
    await desktopPage.getByRole('combobox', { name: '新会话 Agent' }).click();
    await desktopPage.getByRole('option', { name: 'Claude Code', exact: true }).click();
    await send(desktopPage, firstPrompt, 1);
    const publicId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(publicId);
    const file = await transcript(claudeHome);
    const [firstPid] = await readPids(claudePids);
    assert.equal(alive(firstPid), true);
    await waitForExit(firstPid, 75_000);
    await send(desktopPage, nextPrompt, 2);
    const respawned = await readPids(claudePids);
    assert.equal(respawned.length, 2);
    assert.equal(respawned[0], firstPid);
    assert.notEqual(respawned[1], firstPid);
    assert.equal(new URL(desktopPage.url()).searchParams.get('session'), publicId);
    assert.equal(await transcript(claudeHome), file);
    for (const prompt of [firstPrompt, nextPrompt]) {
      assert.equal(
        await desktopPage
          .getByRole('article', { name: '你', exact: true })
          .getByText(prompt, { exact: true })
          .count(),
        1,
      );
    }
  },
);

test(
  'Claude keeps history and resumes ordinary sends after an interrupted dispatch and desktop restart',
  { timeout: 120_000, skip: process.platform === 'win32' },
  async (context) => {
    const held = Promise.withResolvers<void>();
    let countRequests = () => 0;
    const { desktopPage, observerPage, restart, claudeHome, claudePids, savedCode } =
      await bootstrap(context, 'claude', async ({ claudeHome, cleanup }) => {
        countRequests = await installClaudeFixture(claudeHome, cleanup, (requestNumber) => {
          if (requestNumber !== 2) return false;
          held.resolve();
          return true;
        });
        return { controlsFile: '', countRequests, environment: {} };
      });

    const firstPrompt = 'Summarize this document';
    const interruptedPrompt = 'This message was dispatched before restart';
    const newPrompt = 'Continue with this new message only';
    const followUp = 'Send an ordinary follow-up once';
    const fixtureAnswer = 'Local fixture answer';
    const assistant = (page: Page) =>
      page.getByRole('article', { name: 'Claude Code', exact: true });
    const oldReply = (page: Page) =>
      page
        .locator('[data-timeline-item]')
        .filter({ has: assistant(page).getByText(fixtureAnswer, { exact: true }) })
        .first();
    const reopen = (page: Page) =>
      page
        .locator('[data-session-row]')
        .filter({ hasText: firstPrompt })
        .getByRole('button')
        .first()
        .click();
    await desktopPage.getByRole('combobox', { name: '新会话 Agent' }).click();
    await desktopPage.getByRole('option', { name: 'Claude Code', exact: true }).click();
    await send(desktopPage, firstPrompt, 1);
    const publicId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(publicId);
    const oldReplyId = await oldReply(desktopPage).getAttribute('data-timeline-item');
    assert.ok(oldReplyId);
    const file = await transcript(claudeHome);
    const [pid] = await readPids(claudePids);
    await desktopPage.getByRole('textbox', { name: '消息', exact: true }).fill(interruptedPrompt);
    await desktopPage.getByRole('button', { name: '发送消息' }).click();
    await held.promise;
    await desktopPage
      .getByRole('article', { name: '你', exact: true })
      .getByText(firstPrompt, { exact: true })
      .waitFor();
    assert.equal(await oldReply(desktopPage).getAttribute('data-timeline-item'), oldReplyId);
    const deadline = Date.now() + 4000;
    while (!(await readFile(file, 'utf8')).includes(interruptedPrompt) && Date.now() < deadline) {
      await delay(50);
    }
    assert.ok((await readFile(file, 'utf8')).includes(interruptedPrompt));

    const next = await restart();
    await waitForExit(pid);
    const recovered = await next.relaunchDesktop();
    await open(observerPage, next.ready.observeUrl);
    for (const page of [recovered, observerPage]) {
      await reopen(page);
      await page.getByRole('alert').getByText('上一轮执行结果未确认。', { exact: true }).waitFor();
      assert.equal(new URL(page.url()).searchParams.get('session'), publicId);
      assert.equal(await oldReply(page).getAttribute('data-timeline-item'), oldReplyId);
      for (const text of [firstPrompt, interruptedPrompt]) {
        const item = page.getByRole('article', { name: '你', exact: true }).getByText(text, {
          exact: true,
        });
        await item.waitFor();
        assert.equal(await item.count(), 1);
      }
    }
    const continueName = '用新消息继续…';
    assert.equal(await observerPage.getByRole('button', { name: continueName }).count(), 0);
    await recovered.bringToFront();
    const actions = oldReply(recovered).locator('.message-actions');
    await actions.getByRole('button', { name: '复制', exact: true }).click();
    await actions.getByRole('button', { name: '已复制', exact: true }).waitFor();
    const copied = await readFile(join(dirname(savedCode), 'clipboard.jsonl'), 'utf8');
    assert.equal(copied, JSON.stringify(fixtureAnswer) + '\n');
    const input = recovered.getByRole('textbox', { name: '消息', exact: true });
    await input.fill(newPrompt);
    await input.press('Enter');
    assert.equal(await recovered.getByRole('button', { name: '发送消息' }).isDisabled(), true);
    assert.equal(await input.inputValue(), newPrompt);

    const continuation = recovered.getByRole('button', { name: continueName });
    const confirmation = recovered.getByRole('dialog', { name: '上一轮执行结果未确认。' });
    await continuation.click();
    await confirmation.getByRole('button', { name: '取消', exact: true }).click();
    await confirmation.waitFor({ state: 'hidden' });
    assert.equal(await input.inputValue(), newPrompt);
    assert.equal(countRequests(), 2);

    await open(observerPage, next.ready.controlUrls[0]);
    await reopen(observerPage);
    const otherDraft = observerPage.getByRole('textbox', { name: '消息', exact: true });
    const otherPrompt = 'Keep this draft if the session has already continued';
    await otherDraft.fill(otherPrompt);
    await observerPage.getByRole('button', { name: continueName }).click();
    const otherConfirmation = observerPage.getByRole('dialog', {
      name: '上一轮执行结果未确认。',
    });

    await continuation.click();
    await confirmation.getByRole('button', { name: '确认并发送新消息' }).click();
    await assistant(recovered).nth(1).getByText(fixtureAnswer, { exact: true }).waitFor();
    await recovered.locator('form[aria-label="消息输入"] textarea:placeholder-shown').waitFor();
    await observerPage.locator('.message-error').waitFor({ state: 'hidden' });
    await otherConfirmation.getByRole('button', { name: '确认并发送新消息' }).click();
    await observerPage.getByText('会话或草稿已变化。请核对后重新确认，草稿已保留。').waitFor();
    assert.equal(await otherDraft.inputValue(), otherPrompt);
    assert.equal(countRequests(), 3);

    await send(recovered, followUp, 3);
    const verifyHistory = async () => {
      assert.equal(new URL(recovered.url()).searchParams.get('session'), publicId);
      assert.equal(await oldReply(recovered).getAttribute('data-timeline-item'), oldReplyId);
      assert.deepEqual(await assistant(recovered).locator('.markdown').allInnerTexts(), [
        fixtureAnswer,
        fixtureAnswer,
        fixtureAnswer,
      ]);
      assert.deepEqual(
        await recovered
          .getByRole('article', { name: '你', exact: true })
          .locator(':scope > span')
          .allInnerTexts(),
        [firstPrompt, interruptedPrompt, newPrompt, followUp],
      );
      assert.equal(await recovered.locator('.message-error').count(), 0);
      assert.equal(countRequests(), 4);
    };
    await verifyHistory();
    assert.equal(await transcript(claudeHome), file);

    await recovered.reload();
    await ready(recovered);
    await assistant(recovered).nth(2).getByText(fixtureAnswer, { exact: true }).waitFor();
    await verifyHistory();
  },
);
