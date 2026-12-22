import assert from 'node:assert/strict';
import { test } from 'node:test';
import { chromium, type Page } from 'playwright-core';
import { offlineProxy, startOllamaWorkbench } from '../ollama.ts';
import { open, ready } from './fixture.ts';

test(
  'the workbench streams two turns from local Ollama and restores its view',
  {
    timeout: 155_000,
    skip: process.platform === 'win32' ? 'Development adapter requires Unix' : false,
  },
  async (context) => {
    const cancel = new AbortController();
    context.signal.addEventListener('abort', () => cancel.abort(), { once: true });
    const workbench = await startOllamaWorkbench(cancel.signal);
    context.after(() => workbench.close());
    const { runtime } = workbench;
    const browser = await chromium.launch({
      ...(process.env.OMUVO_TEST_CHROME
        ? { executablePath: process.env.OMUVO_TEST_CHROME }
        : { channel: 'chrome' }),
      headless: true,
      chromiumSandbox: true,
      args: [
        '--use-mock-keychain',
        '--disable-notifications',
        '--disable-background-networking',
        '--disable-component-update',
        '--disable-sync',
        '--proxy-server=' + offlineProxy,
        '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
      ],
    });
    context.after(() => browser.close());
    const scope = await browser.newContext({ serviceWorkers: 'block' });
    const errors: string[] = [];
    const unexpectedOrigins: string[] = [];
    await scope.route('**/*', (route) => {
      const { origin } = new URL(route.request().url());
      if (origin === runtime.ready.origin) return route.continue();
      unexpectedOrigins.push(origin);
      return route.abort('blockedbyclient');
    });
    const page = await scope.newPage();
    page.on('pageerror', (error) => errors.push(error.name));
    let deltas = 0;
    const websocket = runtime.ready.origin.replace(/^http:/u, 'ws:') + '/v1';
    await page.routeWebSocket(websocket, (client) => {
      const server = client.connectToServer();
      server.onMessage((message) => {
        if (typeof message === 'string' && message.includes('"kind":"item_text_appended"'))
          deltas += 1;
        client.send(message);
      });
    });
    await open(page, runtime.ready.controlUrls[0]);
    await turn(page, '分析意图：请帮我总结这段文字。', 1);
    assert.ok(deltas > 0, 'first turn must deliver streaming deltas');
    const afterFirst = deltas;
    await turn(page, '继续分析意图：请找出代码中的错误。', 2);
    assert.ok(deltas > afterFirst, 'second turn must deliver streaming deltas');
    assert.equal(await page.getByRole('article', { name: 'Ollama', exact: true }).count(), 2);
    await page.reload({ waitUntil: 'domcontentloaded' });
    await ready(page);
    await page.locator('.assistant-message').nth(1).waitFor();
    assert.equal(await page.locator('.assistant-message').count(), 2);
    assert.deepEqual(errors, []);
    assert.deepEqual(unexpectedOrigins, []);
  },
);

async function turn(page: Page, text: string, expected: number) {
  const prompt = page.getByRole('textbox', { name: '消息', exact: true });
  const send = page.getByRole('button', { name: '发送消息' });
  await prompt.fill(text);
  await send.click();
  const response = page.locator('.assistant-message').nth(expected - 1);
  await response.locator('.markdown > *').first().waitFor({ timeout: 65_000 });
  await send.waitFor({ timeout: 65_000 });
  assert.equal(await page.locator('.assistant-message').count(), expected);
  assert.equal(await prompt.inputValue(), '');
  assert.equal(await page.locator('.message-error').count(), 0);
}
