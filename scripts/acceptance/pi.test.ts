import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import type { Page } from 'playwright-core';
import { bootstrap, open, ready } from './fixture.ts';

async function send(page: Page, prompt: string, turn: number, complete: () => void) {
  const submit = page.getByRole('button', { name: '发送消息' });
  await page.getByRole('textbox', { name: '消息', exact: true }).fill(prompt);
  await submit.click();
  const stop = page.getByRole('button', { name: '停止生成' });
  await page
    .getByRole('article', { name: 'Pi', exact: true })
    .getByText(`Local Pi fixture reply ${turn}`, { exact: true })
    .waitFor({ timeout: 45_000 });
  await stop.waitFor();
  complete();
  await stop.waitFor({ state: 'detached' });
  await submit.waitFor();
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
  'Pi streams to Electron and Chrome and resumes the exact native transcript after restart',
  { timeout: 130_000, skip: process.platform === 'win32' },
  async (context) => {
    const { chromePage, desktopPage, restart, journal, piAgent, piSessions, piRequests } =
      await bootstrap(context, 'pi');
    const settingsPath = join(piAgent, 'settings.json');
    const settingsBefore = await readFile(settingsPath, 'utf8');
    const first = 'First Pi acceptance prompt';
    const second = 'Second Pi acceptance prompt';
    const picker = desktopPage.getByRole('combobox', { name: '新会话 Agent' });
    await picker.waitFor();
    assert.equal(await picker.inputValue(), 'codex');
    await picker.selectOption({ value: 'pi' });
    await send(desktopPage, first, 1, () => {
      assert.equal(piRequests.length, 1);
      piRequests[0].complete();
    });
    const sessionId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(sessionId);
    const original = await nativeSession(piSessions);
    assert.ok(original.text.includes(first));
    await desktopPage.reload();
    await ready(desktopPage);
    await desktopPage.getByRole('article', { name: 'Pi', exact: true }).waitFor();
    assert.equal(new URL(desktopPage.url()).searchParams.get('session'), sessionId);

    const next = await restart();
    await open(chromePage, next.ready.controlUrls[0]);
    await chromePage
      .locator('.organization-row')
      .filter({ hasText: first })
      .getByRole('button')
      .first()
      .click();
    await chromePage.locator('.composer .provider').filter({ hasText: 'Pi' }).waitFor();
    await chromePage
      .getByRole('article', { name: '你' })
      .getByText(first, { exact: true })
      .waitFor();
    assert.equal(new URL(chromePage.url()).searchParams.get('session'), sessionId);
    await send(chromePage, second, 2, () => {
      assert.equal(piRequests.length, 2);
      piRequests[1].complete();
    });
    assert.deepEqual(
      piRequests.map(({ body }) => userPrompts(body)),
      [[first], [first, second]],
    );
    assert.equal(await chromePage.getByRole('article', { name: 'Pi', exact: true }).count(), 2);
    const resumed = await nativeSession(piSessions);
    assert.equal(resumed.path, original.path);
    assert.ok(resumed.text.startsWith(original.text));
    assert.ok(resumed.text.slice(original.text.length).includes(second));
    assert.equal(
      await readFile(settingsPath, 'utf8'),
      settingsBefore,
      'Pi settings must stay intact',
    );
    assert.doesNotMatch(
      await readFile(journal, 'utf8'),
      /thread\/start|turn\/start|thread\/resume/u,
    );
  },
);
