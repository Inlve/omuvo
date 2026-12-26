import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { realpath, symlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import type { Page, WebSocketRoute } from 'playwright-core';
import { decodeControlMessage } from '@omuvo/protocol/v1';
import type { Interaction, Request, Response, TimelineItem } from '@omuvo/protocol/v1';
import { installClaudeControlsModel } from './claude-controls-model.ts';
import { bootstrap, open } from './fixture.ts';

const allowedMarker = 'fixture-only-approved-read';
const declinedMarker = 'fixture-only-declined-read';
const outsideMarker = 'fixture-only-outside-read';

const allow = (page: Page) => page.getByRole('button', { name: '允许此次操作', exact: true });
const decline = (page: Page) => page.getByRole('button', { name: '拒绝', exact: true });

async function send(page: Page, text: string) {
  await page.getByRole('textbox', { name: '消息', exact: true }).fill(text);
  await page.getByRole('button', { name: '发送消息' }).click();
}

async function followUp(page: Page, text: string) {
  await page
    .getByRole('article', { name: 'Claude Code', exact: true })
    .getByText(text, { exact: true })
    .waitFor({ timeout: 35_000 });
  await page.getByRole('button', { name: '停止生成' }).waitFor({ state: 'detached' });
  assert.equal(await page.locator('.message-error').count(), 0);
}

async function observeApprovals(page: Page, origin: string) {
  const approvals = new Map<string, Interaction>();
  const tools = new Map<string, Extract<TimelineItem, { kind: 'tool' }>>();
  const wire: string[] = [];
  const observerAttempt = Promise.withResolvers<Response>();
  const forgedRequest = randomUUID();
  let websocket: WebSocketRoute | undefined;
  const endpoint = new URL('/v1', origin);
  endpoint.protocol = 'ws:';
  await page.routeWebSocket(endpoint.href, (route) => {
    const socket = route.connectToServer();
    websocket = socket;
    socket.onMessage((frame) => {
      wire.push(frame.toString());
      const message = decodeControlMessage(Buffer.from(frame));
      if (message.kind === 'response' && message.requestId === forgedRequest) {
        observerAttempt.resolve(message);
        return;
      }
      if (
        message.kind === 'response' &&
        'result' in message &&
        'view' in message.result &&
        message.result.view.kind === 'snapshot'
      ) {
        for (const interaction of message.result.view.snapshot.interactions) {
          if (interaction.kind === 'approval')
            approvals.set(interaction.interactionId, interaction);
        }
      }
      if (message.kind === 'event' && message.event === 'Session.changed') {
        for (const change of message.data.changes) {
          if (change.kind === 'interaction_opened' && change.interaction.kind === 'approval') {
            approvals.set(change.interaction.interactionId, change.interaction);
          }
          if (change.kind === 'item_upserted' && change.item.kind === 'tool') {
            tools.set(change.item.itemId, change.item);
          }
        }
      }
      route.send(frame);
    });
  });
  return {
    approvals,
    tools,
    wire,
    async tryApproval(sessionId: string, approval: Interaction) {
      assert.ok(websocket);
      const request: Request = {
        kind: 'request',
        requestId: forgedRequest,
        operationId: randomUUID(),
        method: 'Interaction.respond',
        params: {
          sessionId,
          turnId: approval.turnId,
          interactionId: approval.interactionId,
          response: { kind: 'approval', decision: 'acceptOnce' },
        },
      };
      websocket.send(JSON.stringify(request));
      return observerAttempt.promise;
    },
  };
}

test(
  'Claude Read requires approval and only an authorized native Read sees workspace content',
  { timeout: 140_000, skip: process.platform === 'win32' },
  async (context) => {
    const scenarios = [
      {
        prompt: 'Decline fixture Read',
        file: 'decline.txt',
        reply: 'Native response after decline',
      },
      {
        prompt: 'Approve fixture Read',
        file: 'approve.txt',
        reply: 'Native response after approval',
      },
      {
        prompt: 'Reject outside fixture Read',
        file: '../outside.txt',
        reply: 'Native response after outside denial',
      },
      {
        prompt: 'Reject symlink fixture Read',
        file: 'link.txt',
        reply: 'Native response after symlink denial',
      },
    ];
    let requests: Awaited<ReturnType<typeof installClaudeControlsModel>>['requests'] = [];
    const { runtime, desktopPage, observerPage } = await bootstrap(
      context,
      'claude',
      async ({ root, workspace, claudeHome, cleanup }) => {
        await Promise.all([
          writeFile(join(workspace, 'decline.txt'), declinedMarker),
          writeFile(join(workspace, 'approve.txt'), allowedMarker),
          writeFile(join(root, 'outside.txt'), outsideMarker),
          symlink(join(root, 'outside.txt'), join(workspace, 'link.txt')),
        ]);
        const directory = await realpath(workspace);
        const model = await installClaudeControlsModel(
          claudeHome,
          scenarios.map((scenario) => ({ ...scenario, path: join(directory, scenario.file) })),
          cleanup,
        );
        requests = model.requests;
        const controlsFile = join(root, 'claude-controls.json');
        await writeFile(controlsFile, JSON.stringify({ read: true }));
        return {
          controlsFile,
          countRequests: () => requests.length,
          environment: model.environment,
        };
      },
    );
    const observer = await observeApprovals(observerPage, runtime.ready.origin);
    await open(observerPage, runtime.ready.observeUrl);
    const picker = desktopPage.getByRole('combobox', { name: '新会话 Agent' });
    await picker.click();
    await desktopPage.getByRole('option', { name: 'Claude Code', exact: true }).click();
    await send(desktopPage, scenarios[0].prompt);
    await decline(desktopPage).waitFor();
    const sessionId = new URL(desktopPage.url()).searchParams.get('session');
    assert.ok(sessionId);
    const observedUrl = new URL('/', runtime.ready.origin);
    observedUrl.searchParams.set('session', sessionId);
    await open(observerPage, observedUrl.href);
    await allow(observerPage).waitFor();
    assert.ok(await allow(observerPage).isDisabled());
    const [approval] = [...observer.approvals.values()];
    assert.ok(approval);
    assert.match([approval.title, approval.reason].join(' '), /decline\.txt/u);
    const forbidden = await observer.tryApproval(sessionId, approval);
    assert.ok('error' in forbidden);
    assert.equal(forbidden.error.code, 'unsupported_method');
    assert.equal(requests.length, 1, 'An observer may not trigger native Read');
    await decline(desktopPage).click();
    await followUp(desktopPage, scenarios[0].reply);

    await send(desktopPage, scenarios[1].prompt);
    await allow(desktopPage).waitFor();
    assert.equal(requests.length, 3, 'Ambient user settings may not allow Read automatically');
    await allow(desktopPage).click();
    await followUp(desktopPage, scenarios[1].reply);

    for (const scenario of scenarios.slice(2)) {
      await send(desktopPage, scenario.prompt);
      await followUp(desktopPage, scenario.reply);
    }
    await followUp(observerPage, scenarios[3].reply);
    assert.equal(
      observer.approvals.size,
      2,
      'Out-of-root and symlink targets must not reach approval',
    );
    const tools = [...observer.tools.values()];
    assert.equal(tools.length, scenarios.length, 'Every native Read has one shared tool item');
    assert.deepEqual(
      tools.map(({ title, toolKind, status, text }) => ({ title, toolKind, status, text })),
      ['failed', 'completed', 'failed', 'failed'].map((status) => ({
        title: 'Read',
        toolKind: 'read',
        status,
        text: undefined,
      })),
    );
    assert.equal(requests.length, 8);
    assert.ok(requests.every(({ tools }) => tools.length === 1 && tools[0] === 'Read'));
    const results = scenarios.map(
      ({ prompt }) =>
        requests.find((request) => request.prompt === prompt && request.result)?.result,
    );
    assert.ok(results.every(Boolean));
    assert.deepEqual(
      results.map((result) => result?.is_error === true),
      [true, false, true, true],
    );
    assert.ok(JSON.stringify(results[1]?.content).includes(allowedMarker));
    const allNativeResults = JSON.stringify(results);
    const publicWire = observer.wire.join('\n');
    for (const marker of [declinedMarker, outsideMarker])
      assert.ok(!allNativeResults.includes(marker));
    for (const marker of [allowedMarker, declinedMarker, outsideMarker])
      assert.ok(!publicWire.includes(marker));
  },
);
