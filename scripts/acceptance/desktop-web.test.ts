import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import type { Page, WebSocketRoute } from 'playwright-core';
import type { Message, Request, Response } from '../../packages/protocol/src/v1.generated.ts';
import { bootstrap, open, ready } from './fixture.ts';

const workstationRequired =
  process.platform === 'win32' ? 'Native fixture uses a Unix executable' : false;
const socketPath = /^ws:\/\/127\.0\.0\.1:[0-9]+\/v1$/u;

async function waitFor(predicate: () => boolean | Promise<boolean>, label: string) {
  const deadline = Date.now() + 12_000;
  while (Date.now() < deadline) {
    if (await predicate()) return;
    await delay(25);
  }
  assert.fail(label);
}

function sessionUrl(origin: string, sessionId: string): string {
  const url = new URL('/', origin);
  url.searchParams.set('session', sessionId);
  return url.href;
}

function composer(page: Page) {
  return page.getByRole('textbox', { name: '消息', exact: true });
}

function stop(page: Page) {
  return page.getByRole('button', { name: '停止生成' });
}

function send(page: Page) {
  return page.getByRole('button', { name: '发送消息' });
}

async function watchWire(page: Page) {
  let client: WebSocketRoute | undefined;
  let server: WebSocketRoute | undefined;
  let pauseEvents = false;
  let refuseReconnect = false;
  let queued: Array<string | Buffer> = [];
  let resumeCount = 0;
  let appendCount = 0;
  let cursorExpired = false;
  let approval: Extract<Request, { method: 'Interaction.respond' }> | undefined;
  let approvalCount = 0;
  let dropApprovalReply = false;
  let holdReceiptLookups = false;
  let heldReceiptLookups: Array<string | Buffer> = [];
  let lastStop: Extract<Request, { method: 'Turn.stop' }> | undefined;
  let runningTurnId: string | undefined;
  let staleRequestId: string | undefined;
  let staleResponse: Response | undefined;
  const authorizedClosures: Array<string | undefined> = [];

  function deliver(route: WebSocketRoute, frame: string | Buffer, message: Message) {
    if (message.kind === 'event' && message.event === 'Session.changed') {
      for (const change of message.data.changes) {
        if (change.kind === 'item_text_appended') appendCount += 1;
        if (change.kind === 'turn_set' && change.turn.status === 'running') {
          runningTurnId = change.turn.turnId;
        }
        if (change.kind === 'interaction_closed' && change.outcome === 'responded') {
          authorizedClosures.push(change.operationId);
        }
      }
    }
    if (
      message.kind === 'response' &&
      'result' in message &&
      'view' in message.result &&
      message.result.view.kind === 'snapshot' &&
      message.result.view.resetReason === 'cursor_expired'
    ) {
      cursorExpired = true;
    }
    route.send(frame);
  }

  await page.routeWebSocket(socketPath, (route) => {
    if (refuseReconnect) {
      void route.close({ code: 1012, reason: 'fixture paused' });
      return;
    }
    client = route;
    const connection = route.connectToServer();
    server = connection;
    route.onMessage((frame) => {
      const message = JSON.parse(frame.toString()) as Message;
      if (message.kind === 'request') {
        if (message.method === 'Session.subscribe' && message.params.cursor) resumeCount += 1;
        if (message.method === 'Interaction.respond') {
          approval = message;
          approvalCount += 1;
        }
        if (message.method === 'Operation.get' && holdReceiptLookups) {
          heldReceiptLookups.push(frame);
          return;
        }
        if (message.method === 'Turn.stop') lastStop = message;
      }
      connection.send(frame);
    });
    connection.onMessage((frame) => {
      const message = JSON.parse(frame.toString()) as Message;
      if (
        dropApprovalReply &&
        message.kind === 'response' &&
        message.requestId === approval?.requestId
      )
        return;
      if (message.kind === 'response' && message.requestId === staleRequestId) {
        staleResponse = message;
        return;
      }
      if (message.kind === 'event' && pauseEvents) {
        if (queued.length >= 32) throw new Error('Too many fixture events');
        queued.push(frame);
        return;
      }
      deliver(route, frame, message);
    });
  });

  return {
    get appendCount() {
      return appendCount;
    },
    get cursorExpired() {
      return cursorExpired;
    },
    get approval() {
      return approval;
    },
    get approvalCount() {
      return approvalCount;
    },
    get pendingReceiptLookups() {
      return heldReceiptLookups.length;
    },
    withholdApprovalReceipt() {
      dropApprovalReply = true;
      holdReceiptLookups = true;
    },
    releaseReceiptLookups() {
      holdReceiptLookups = false;
      for (const request of heldReceiptLookups) server?.send(request);
      heldReceiptLookups = [];
    },
    get runningTurnId() {
      return runningTurnId;
    },
    async repeatStopWithNewId(turnId: string) {
      assert.ok(server && lastStop);
      assert.equal(lastStop.params.turnId, turnId);
      staleRequestId = randomUUID();
      server.send(
        JSON.stringify({ ...lastStop, requestId: staleRequestId, operationId: randomUUID() }),
      );
      await waitFor(() => staleResponse !== undefined, 'No response to stop for the previous turn');
      assert.ok(staleResponse && 'error' in staleResponse);
      return staleResponse.error.details?.reason;
    },
    get closures() {
      return authorizedClosures;
    },
    get resumes() {
      return resumeCount;
    },
    holdEvents() {
      pauseEvents = true;
    },
    deliverEvents() {
      pauseEvents = false;
      for (const frame of queued) {
        if (client) deliver(client, frame, JSON.parse(frame.toString()) as Message);
      }
      queued = [];
    },
    async disconnect() {
      refuseReconnect = true;
      pauseEvents = false;
      queued = [];
      await Promise.allSettled([
        client?.close({ code: 1012, reason: 'fixture disconnect' }),
        server?.close({ code: 1012, reason: 'fixture disconnect' }),
      ]);
    },
    allowReconnect() {
      refuseReconnect = false;
    },
  };
}

test(
  'Chrome sends through genuine Codex and Electron reloads the active local session',
  { timeout: 85_000, skip: workstationRequired },
  async (context) => {
    const { runtime, desktopPage, chromePage, observerPage, model } = await bootstrap(
      context,
      'native',
    );
    const [webWire, desktopWire] = await Promise.all([
      watchWire(chromePage),
      watchWire(desktopPage),
    ]);
    await Promise.all([
      open(chromePage, runtime.ready.controlUrls[0]),
      open(observerPage, runtime.ready.observeUrl),
    ]);
    const prompt = 'Native acceptance prompt';
    await composer(chromePage).fill(prompt);
    await send(chromePage).click();
    await waitFor(() => Boolean(model.stream), 'Codex did not contact the synthetic model');
    await chromePage
      .getByRole('article', { name: 'Codex' })
      .getByText('Markdown', { exact: true })
      .waitFor();
    const sessionId = new URL(chromePage.url()).searchParams.get('session');
    assert.ok(sessionId, 'Chrome did not select the created session');
    const url = sessionUrl(runtime.ready.origin, sessionId);

    await Promise.all([open(desktopPage, url), open(observerPage, url)]);
    await stop(desktopPage).waitFor();
    assert.equal(await stop(observerPage).isDisabled(), true);
    await desktopPage.reload();
    await ready(desktopPage);
    await stop(desktopPage).waitFor();
    await desktopPage
      .getByRole('article', { name: 'Codex' })
      .getByText('Markdown', { exact: true })
      .waitFor();
    const stream = model.stream;
    assert.ok(stream);
    await desktopWire.disconnect();
    const before = webWire.appendCount;
    for (let index = 0; index < 72; index += 1) {
      stream.append(' continuation');
      await delay(12);
    }
    await waitFor(
      () => webWire.appendCount >= before + 72,
      'The synthetic stream did not exceed the replay window',
    );
    desktopWire.allowReconnect();
    await waitFor(
      () => desktopWire.cursorExpired,
      'Desktop did not recover with a cursor_expired snapshot',
    );
    await desktopPage
      .getByRole('article', { name: 'Codex' })
      .getByText(/continuation/u)
      .waitFor();
    stream.complete();
    await stop(desktopPage).waitFor({ state: 'detached' });
    await chromePage.reload();
    await ready(chromePage);
    await chromePage
      .getByRole('article', { name: '你' })
      .getByText(prompt, { exact: true })
      .waitFor();
    await chromePage
      .locator('article[aria-label="Codex"] strong')
      .getByText('Markdown', { exact: true })
      .waitFor();
    await observerPage
      .getByRole('article', { name: 'Codex' })
      .getByText('Markdown', { exact: true })
      .waitFor();
    assert.equal(model.count, 1, 'Reload or observation dispatched an extra model call');
  },
);

test(
  'Desktop and Web arbitrate opposing approvals, fence old stops and isolate drafts on session switches',
  { timeout: 85_000, skip: workstationRequired },
  async (context) => {
    const { runtime, desktopPage, chromePage, observerPage, journal, savedCode } = await bootstrap(
      context,
      'scripted',
    );
    const copiedText = join(dirname(savedCode), 'clipboard.jsonl');
    await chromePage.addInitScript(() => {
      const values: string[] = [];
      Object.defineProperty(navigator, 'clipboard', {
        value: {
          async writeText(text: string) {
            values.push(text);
          },
        },
      });
      Object.defineProperty(globalThis, 'copiedFixtureText', { value: values });
    });
    const [alpha, beta, observer] = await Promise.all([
      watchWire(chromePage),
      watchWire(desktopPage),
      watchWire(observerPage),
    ]);
    await Promise.all([
      open(chromePage, runtime.ready.controlUrls[0]),
      open(observerPage, runtime.ready.observeUrl),
      desktopPage.reload(),
    ]);
    await ready(desktopPage);
    const debugging = await desktopPage.context().newCDPSession(desktopPage);
    try {
      const activationDeadline = Date.now() + 10_000;
      for (;;) {
        const activation = await debugging.send('Runtime.evaluate', {
          expression: 'navigator.userActivation.isActive',
          userGesture: false,
        });
        if (activation.result.value === false) break;
        assert.ok(Date.now() < activationDeadline, 'desktop transient activation should expire');
        await delay(100);
      }
      const withoutGesture = await debugging.send('Runtime.evaluate', {
        expression: 'window.omuvoPlatform.writeClipboardText("no user activation")',
        awaitPromise: true,
        userGesture: false,
      });
      assert.equal(withoutGesture.result.value, 'unavailable');
      const oversize = await debugging.send('Runtime.evaluate', {
        expression: 'window.omuvoPlatform.writeClipboardText("字".repeat(90000))',
        awaitPromise: true,
        userGesture: true,
      });
      assert.equal(oversize.result.value, 'failed');
      await assert.rejects(readFile(copiedText), { code: 'ENOENT' });
    } finally {
      await debugging.detach();
    }
    const entry = (page: Page, name = 'Existing history') =>
      page.getByRole('button', { name, exact: true });
    await Promise.all([
      entry(chromePage).click(),
      entry(desktopPage).click(),
      entry(observerPage).click(),
    ]);
    const draft = 'Desktop competing draft';
    await composer(desktopPage).fill(draft);
    await composer(chromePage).fill('approval');
    await waitFor(() => send(desktopPage).isEnabled(), 'Desktop draft was not ready');

    beta.holdEvents();
    await send(chromePage).click();
    const approve = (page: Page) => page.getByRole('button', { name: '允许此次操作' });
    const decline = (page: Page) => page.getByRole('button', { name: '拒绝', exact: true });
    await approve(chromePage).waitFor();
    await approve(observerPage).waitFor();
    assert.equal(await approve(observerPage).isDisabled(), true);
    assert.equal(await chromePage.getByRole('button', { name: '取消', exact: true }).count(), 0);
    await send(desktopPage).click();
    await desktopPage.getByText(/草稿已保留/u).waitFor();
    assert.equal(await composer(desktopPage).inputValue(), draft);
    beta.deliverEvents();
    await approve(desktopPage).waitFor();

    const codeBlock = (page: Page) =>
      page.locator('.code-block').filter({ hasText: 'const fixtureValue = 42;' });
    const copyCode = (page: Page) =>
      codeBlock(page).getByRole('button', { name: '复制', exact: true });
    const saveCode = (page: Page) =>
      codeBlock(page).getByRole('button', { name: '保存代码…', exact: true });
    await Promise.all([
      copyCode(chromePage).waitFor(),
      copyCode(desktopPage).waitFor(),
      saveCode(desktopPage).waitFor(),
    ]);
    assert.equal(await saveCode(chromePage).count(), 0);
    const fixtureCode = 'const fixtureValue = 42;\n';
    for (const page of [desktopPage, chromePage]) {
      await copyCode(page).click();
      await codeBlock(page).getByRole('button', { name: '已复制', exact: true }).waitFor();
    }
    await saveCode(desktopPage).click();
    await codeBlock(desktopPage).getByRole('button', { name: '已保存', exact: true }).waitFor();
    assert.equal(await readFile(savedCode, 'utf8'), 'const fixtureValue = 42;\n');

    await waitFor(
      async () =>
        (await approve(chromePage).isEnabled()) && (await decline(desktopPage).isEnabled()),
      'Both controllers must be ready to respond',
    );
    alpha.holdEvents();
    beta.holdEvents();
    await Promise.all([approve(chromePage).click(), decline(desktopPage).click()]);
    alpha.deliverEvents();
    await waitFor(
      () => Boolean(alpha.approval && beta.approval) && alpha.closures.length === 1,
      'Both controllers did not attempt approval or no native closure was confirmed',
    );
    await waitFor(
      () => stop(desktopPage).isEnabled(),
      'Desktop did not settle its approval request before the replay test',
    );
    await beta.disconnect();
    beta.allowReconnect();
    await waitFor(
      () => beta.resumes > 0 && beta.closures.length === 1,
      'Desktop missed the replayed approval',
    );
    await waitFor(() => observer.closures.length === 1, 'Observer missed the approval closure');
    assert.deepEqual(alpha.approval?.params.response, { kind: 'approval', decision: 'acceptOnce' });
    assert.deepEqual(beta.approval?.params.response, { kind: 'approval', decision: 'decline' });
    assert.equal(alpha.approval?.params.interactionId, beta.approval?.params.interactionId);
    const winner = alpha.closures[0];
    assert.ok(winner && [alpha.approval?.operationId, beta.approval?.operationId].includes(winner));
    assert.equal(beta.closures[0], alpha.closures[0]);
    assert.equal(observer.closures[0], undefined);
    await approve(desktopPage).waitFor({ state: 'detached' });
    assert.equal(await composer(desktopPage).inputValue(), draft);

    const firstTurnId = alpha.runningTurnId;
    assert.ok(firstTurnId);
    alpha.holdEvents();
    await stop(desktopPage).click();
    await stop(desktopPage).waitFor({ state: 'detached' });
    await stop(chromePage).click();
    await chromePage.getByText(/当前轮次已经变化|任务已经结束/u).waitFor();
    alpha.deliverEvents();
    await stop(chromePage).waitFor({ state: 'detached' });
    for (const page of [desktopPage, chromePage]) {
      const message = page.locator('.assistant-message').filter({ has: codeBlock(page) });
      const messageActions = message.locator('.message-actions');
      await messageActions.getByRole('button', { name: '复制', exact: true }).click();
      await messageActions.getByRole('button', { name: '已复制', exact: true }).waitFor();
    }
    const nativeText = (await readFile(copiedText, 'utf8'))
      .trimEnd()
      .split('\n')
      .map((line) => JSON.parse(line) as unknown);
    assert.deepEqual(nativeText, [fixtureCode, 'Fixture turn 1\n\n```js\n' + fixtureCode + '```']);
    assert.deepEqual(await chromePage.evaluate('window.copiedFixtureText'), nativeText);
    const actions = (await readFile(journal, 'utf8')).trim().split('\n');
    assert.equal(actions.filter((event) => event === 'turn/start').length, 1);
    assert.equal(actions.filter((event) => event === 'native/approval').length, 1);
    assert.deepEqual(
      actions.filter((event) => event.startsWith('native/approval:')),
      [
        winner === alpha.approval?.operationId
          ? 'native/approval:accept'
          : 'native/approval:decline',
      ],
    );
    assert.equal(actions.filter((event) => event === 'turn/interrupt').length, 1);

    await composer(chromePage).fill('Second conversation turn');
    await send(chromePage).click();
    const secondReply = (page: Page) =>
      page.getByRole('article', { name: 'Codex' }).getByText('Fixture turn 2', { exact: true });
    await Promise.all([secondReply(chromePage).waitFor(), secondReply(desktopPage).waitFor()]);
    assert.ok(alpha.runningTurnId);
    assert.notEqual(alpha.runningTurnId, firstTurnId);
    assert.equal(beta.runningTurnId, alpha.runningTurnId);
    await waitFor(() => stop(chromePage).isEnabled(), 'Second turn did not become controllable');
    assert.equal(await alpha.repeatStopWithNewId(firstTurnId), 'stale_turn');
    assert.equal(await stop(chromePage).isEnabled(), true);

    const controllers = [
      { page: chromePage, firstDraft: 'Chrome first draft', otherDraft: 'Chrome other draft' },
      { page: desktopPage, firstDraft: draft, otherDraft: 'Desktop other draft' },
    ];
    await composer(chromePage).fill(controllers[0].firstDraft);
    await Promise.all(
      controllers.map(async ({ page, firstDraft, otherDraft }) => {
        const switchTo = async (name: string) => {
          await entry(page, name).click();
          await page.getByRole('heading', { name, exact: true }).waitFor();
        };
        assert.equal(await composer(page).inputValue(), firstDraft);
        await switchTo('Other history');
        assert.equal(await composer(page).inputValue(), '');
        assert.equal(await stop(page).count(), 0);
        assert.equal(await secondReply(page).count(), 0);
        await composer(page).fill(otherDraft);
        await switchTo('Existing history');
        await stop(page).waitFor();
        await secondReply(page).waitFor();
        assert.equal(await composer(page).inputValue(), firstDraft);
        await switchTo('Other history');
        assert.equal(await composer(page).inputValue(), otherDraft);
        await switchTo('Existing history');
        await stop(page).waitFor();
      }),
    );

    await stop(chromePage).click();
    await Promise.all(controllers.map(({ page }) => stop(page).waitFor({ state: 'detached' })));
    const finalActions = (await readFile(journal, 'utf8')).trim().split('\n');
    assert.equal(finalActions.filter((event) => event === 'turn/start').length, 2);
    assert.equal(finalActions.filter((event) => event === 'native/approval').length, 1);
    assert.equal(finalActions.filter((event) => event === 'turn/interrupt').length, 2);
    assert.deepEqual(
      finalActions.filter((event) => event.startsWith('native/interrupt:')),
      ['native/interrupt:native-turn-1', 'native/interrupt:native-turn-2'],
    );
    const contentBeforeNavigation = await readFile(copiedText, 'utf8');
    const otherDocument = await desktopPage.goto(new URL('/index.html', runtime.ready.origin).href);
    assert.equal(otherDocument?.status(), 200);
    const otherDebugging = await desktopPage.context().newCDPSession(desktopPage);
    try {
      const outsideWorkbench = await otherDebugging.send('Runtime.evaluate', {
        expression: `navigator.userActivation.isActive
          ? window.omuvoPlatform.writeClipboardText('outside workbench')
          : 'missing user activation'`,
        awaitPromise: true,
        userGesture: true,
      });
      assert.equal(outsideWorkbench.result.value, 'unavailable');
    } finally {
      await otherDebugging.detach();
    }
    assert.equal(await readFile(copiedText, 'utf8'), contentBeforeNavigation);
  },
);

test(
  'Desktop and Web recover a lost approval receipt without retrying the write',
  { timeout: 85_000, skip: workstationRequired },
  async (context) => {
    const { runtime, desktopPage, chromePage, journal } = await bootstrap(context, 'scripted');
    const [desktopWire, webWire] = await Promise.all([
      watchWire(desktopPage),
      watchWire(chromePage),
    ]);
    await Promise.all([open(chromePage, runtime.ready.controlUrls[0]), desktopPage.reload()]);
    await ready(desktopPage);
    await Promise.all(
      [desktopPage, chromePage].map((page) =>
        page.getByRole('button', { name: 'Existing history', exact: true }).click(),
      ),
    );
    await composer(chromePage).fill('approval');
    await send(chromePage).click();
    const approve = desktopPage.getByRole('button', { name: '允许此次操作' });
    await waitFor(() => approve.isEnabled(), 'Desktop approval did not become writable');
    desktopWire.holdEvents();
    desktopWire.withholdApprovalReceipt();
    await approve.click();
    await waitFor(
      () => webWire.closures.length === 1,
      'Web did not observe the confirmed approval',
    );
    assert.equal(webWire.closures[0], desktopWire.approval?.operationId);
    await desktopWire.disconnect();
    desktopWire.allowReconnect();
    await waitFor(
      () => desktopWire.resumes > 0 && desktopWire.closures.length === 1,
      'Desktop did not replay the confirmed approval',
    );
    await approve.waitFor({ state: 'detached' });
    await waitFor(
      () => desktopWire.pendingReceiptLookups > 0,
      'Desktop did not query the original operation',
    );
    assert.equal(await stop(desktopPage).isDisabled(), true);
    assert.equal(desktopWire.approvalCount, 1);

    desktopWire.releaseReceiptLookups();
    await waitFor(() => stop(desktopPage).isEnabled(), 'Receipt did not release the write lock');
    await stop(desktopPage).click();
    await stop(desktopPage).waitFor({ state: 'detached' });
    assert.equal(desktopWire.approvalCount, 1);
    const actions = (await readFile(journal, 'utf8')).trim().split('\n');
    assert.equal(actions.filter((event) => event === 'native/approval').length, 1);
    assert.equal(actions.filter((event) => event === 'turn/interrupt').length, 1);
  },
);
