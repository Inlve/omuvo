import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import type { Page } from 'playwright-core';
import { assertDefaultAgent, bootstrap, open, ready } from './fixture.ts';
import { alive, readPids, waitForExit } from './native-process.ts';

const checkIdle = process.env.OMUVO_TEST_IDLE === '1';

async function send(page: Page, prompt: string, turn: number, complete: () => void) {
  const submit = page.getByRole('button', { name: '发送消息' });
  await page.getByRole('textbox', { name: '消息', exact: true }).fill(prompt);
  await submit.click();
  const stop = page.getByRole('button', { name: '停止生成' });
  const answers = page.getByRole('article', { name: 'Pi', exact: true });
  await answers
    .nth(turn - 1)
    .getByText(`Local Pi fixture reply ${turn}`, { exact: true })
    .waitFor({ timeout: 45_000 });
  await stop.waitFor();
  await page.locator('[data-model-status]').filter({ hasText: '本轮模型: fixture' }).waitFor();
  complete();
  await stop.waitFor({ state: 'detached' });
  await submit.waitFor();
  assert.equal(await answers.count(), turn);
  assert.equal(await page.locator('.message-error').count(), 0);
}

async function nativeSession(directory: string) {
  const files = (await readdir(directory, { recursive: true })).filter((file) =>
    file.endsWith('.jsonl'),
  );
  assert.equal(files.length, 1, 'Pi must keep exactly one native transcript');
  const path = join(directory, files[0]);
  return { path, text: await readFile(path, 'utf8') };
}

function userPrompts(body: string): string[] {
  const request = JSON.parse(body) as {
    messages: Array<{ role: string; content: string | Array<{ type: string; text?: string }> }>;
    tools?: unknown[];
  };
  assert.equal(request.tools?.length ?? 0, 0, 'The Pi text profile must not expose tools');
  return request.messages
    .filter(({ role }) => role === 'user')
    .map(({ content }) =>
      typeof content === 'string' ? content : content.map(({ text }) => text ?? '').join(''),
    );
}

test(
  'Pi reuses its native process after desktop reload and streams to Chrome after Runtime restart',
  { timeout: checkIdle ? 310_000 : 190_000, skip: process.platform === 'win32' },
  async (context) => {
    const { chromePage, desktopPage, restart, journal, piAgent, piPids, piSessions, piRequests } =
      await bootstrap(context, 'pi');
    const settingsPath = join(piAgent, 'settings.json');
    const settingsBefore = await readFile(settingsPath, 'utf8');
    const first = 'First Pi acceptance prompt';
    const second = 'Second Pi acceptance prompt';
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
    await desktopPage.getByRole('option', { name: 'Pi', exact: true }).click();
    await picker.getByText('Pi', { exact: true }).waitFor();
    await send(desktopPage, first, 1, () => {
      assert.equal(piRequests.length, 1);
      piRequests[0].complete();
    });
    const sessionId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(sessionId);
    const original = await nativeSession(piSessions);
    assert.ok(original.text.includes(first));
    const [firstPid, ...otherPids] = await readPids(piPids);
    assert.deepEqual(otherPids, []);
    assert.equal(alive(firstPid), true);
    await desktopPage.reload();
    await ready(desktopPage);
    await desktopPage.getByRole('article', { name: 'Pi', exact: true }).waitFor();
    await desktopPage.locator('[data-session-agent-name]').filter({ hasText: 'Pi' }).waitFor();
    assert.equal(new URL(desktopPage.url()).searchParams.get('session'), sessionId);
    await send(desktopPage, second, 2, () => {
      assert.equal(piRequests.length, 2);
      piRequests[1].complete();
    });
    assert.deepEqual(await readPids(piPids), [firstPid]);
    assert.equal(alive(firstPid), true);
    const reused = await nativeSession(piSessions);
    assert.equal(reused.path, original.path);
    assert.ok(reused.text.startsWith(original.text));
    assert.ok(reused.text.slice(original.text.length).includes(second));
    let activePid = firstPid;
    let history = reused;
    const prompts = [first, second];
    const expectedPids = [firstPid];
    if (checkIdle) {
      await delay(30_000, undefined, { signal: context.signal });
      assert.equal(alive(firstPid), true, 'Pi must stay alive halfway through its idle lease');
      await waitForExit(firstPid, 40_000);
      const afterIdle = 'Pi acceptance prompt after idle release';
      prompts.push(afterIdle);
      await send(desktopPage, afterIdle, prompts.length, () => {
        assert.equal(piRequests.length, prompts.length);
        piRequests[prompts.length - 1].complete();
      });
      const [previousPid, newPid, ...extraPids] = await readPids(piPids);
      assert.equal(previousPid, firstPid);
      assert.notEqual(newPid, firstPid);
      assert.deepEqual(extraPids, []);
      assert.equal(alive(newPid), true);
      activePid = newPid;
      expectedPids.push(newPid);
      history = await nativeSession(piSessions);
      assert.equal(history.path, original.path);
      assert.ok(history.text.startsWith(reused.text));
      assert.ok(history.text.slice(reused.text.length).includes(afterIdle));
      assert.equal(new URL(desktopPage.url()).searchParams.get('session'), sessionId);
    }

    const next = await restart();
    await waitForExit(activePid);
    await open(chromePage, next.ready.controlUrls[0]);
    await chromePage
      .locator('[data-session-row]')
      .filter({ hasText: first })
      .getByRole('button')
      .first()
      .click();
    await chromePage.locator('[data-session-agent-name]').filter({ hasText: 'Pi' }).waitFor();
    await chromePage
      .locator('[data-model-status]')
      .filter({ hasText: '上轮模型: fixture' })
      .waitFor();
    for (const prompt of prompts) {
      await chromePage
        .getByRole('article', { name: '你' })
        .getByText(prompt, { exact: true })
        .waitFor();
    }
    assert.equal(new URL(chromePage.url()).searchParams.get('session'), sessionId);
    const afterRestart = 'Pi acceptance prompt after Runtime restart';
    prompts.push(afterRestart);
    await send(chromePage, afterRestart, prompts.length, () => {
      assert.equal(piRequests.length, prompts.length);
      piRequests[prompts.length - 1].complete();
    });
    assert.deepEqual(
      piRequests.map(({ body }) => userPrompts(body)),
      prompts.map((_, index) => prompts.slice(0, index + 1)),
    );
    assert.equal(
      await chromePage.getByRole('article', { name: '你', exact: true }).count(),
      prompts.length,
    );
    const respawned = await readPids(piPids);
    assert.equal(respawned.length, expectedPids.length + 1);
    assert.deepEqual(respawned.slice(0, -1), expectedPids);
    const nextPid = respawned[expectedPids.length];
    assert.notEqual(nextPid, activePid);
    assert.equal(alive(nextPid), true);
    const resumed = await nativeSession(piSessions);
    assert.equal(resumed.path, original.path);
    assert.ok(resumed.text.startsWith(history.text));
    assert.ok(resumed.text.slice(history.text.length).includes(afterRestart));
    assert.equal(
      await readFile(settingsPath, 'utf8'),
      settingsBefore,
      'Pi settings must stay intact',
    );
    assert.doesNotMatch(
      await readFile(journal, 'utf8'),
      /thread\/start|turn\/start|thread\/resume/u,
    );
    await next.stop();
    await waitForExit(nextPid);
  },
);
