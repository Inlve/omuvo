import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { on, once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test, type TestContext } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { decodeControlMessage } from '../../packages/protocol/src/v1.ts';
import type { Request, Response, Turn } from '../../packages/protocol/src/v1.ts';
import { startRustRuntime } from '../start.ts';
import { bootstrap, installScriptedCodex, open } from './fixture.ts';

async function connectController(context: TestContext, origin: string, accessUrl: string) {
  const redeemed = await fetch(accessUrl, { redirect: 'manual' });
  assert.equal(redeemed.status, 303);
  const [header] = redeemed.headers.getSetCookie();
  assert.ok(header);
  const cookie = header.split(';', 1)[0];
  const endpoint = new URL('/v1', origin);
  endpoint.protocol = 'ws:';
  const socket = new WebSocket(endpoint, { headers: { Origin: origin, Cookie: cookie } });
  const signal = AbortSignal.timeout(15_000);
  context.after(() => socket.close());
  const messages = on(socket, 'message', { close: ['close'], signal });
  await Promise.race([
    once(socket, 'open', { signal }),
    once(socket, 'error', { signal }).then(() => assert.fail('WebSocket upgrade failed')),
  ]);
  async function call(request: Request): Promise<Response> {
    socket.send(JSON.stringify(request));
    for (let next = await messages.next(); !next.done; next = await messages.next()) {
      const [frame] = next.value;
      assert.equal(typeof frame.data, 'string');
      const message = decodeControlMessage(Buffer.from(frame.data));
      if (message.kind === 'response' && message.requestId === request.requestId) return message;
    }
    assert.fail('Runtime closed before answering');
  }
  const hello = await call({
    kind: 'request',
    requestId: randomUUID(),
    method: 'Protocol.hello',
    params: {
      supportedVersions: ['1'],
      requestedCapabilities: ['Session.list', 'Session.subscribe', 'Turn.start', 'Operation.get'],
    },
  });
  assert.ok('result' in hello && 'capabilities' in hello.result);
  return call;
}

test(
  'Two controllers retain an unknown dispatch without repeating it',
  { timeout: 25_000, skip: process.platform === 'win32' },
  async (context) => {
    const root = await mkdtemp(join(tmpdir(), 'omuvo-lifecycle-'));
    let runtime: Awaited<ReturnType<typeof startRustRuntime>> | undefined;
    context.after(async () => {
      await runtime?.stop();
      await rm(root, { recursive: true, force: true });
    });
    const home = join(root, 'home');
    const codexHome = join(home, 'codex');
    const workspace = join(root, 'project');
    const webRoot = join(root, 'web');
    const executable = join(root, 'fixture-codex');
    const journal = join(root, 'journal');
    await Promise.all([mkdir(codexHome, { recursive: true }), mkdir(workspace), mkdir(webRoot)]);
    await writeFile(join(webRoot, 'index.html'), '<!doctype html><title>omuvo fixture</title>');
    await installScriptedCodex(executable, workspace, journal);
    runtime = await startRustRuntime({
      binary: process.env.OMUVO_TEST_RUNTIME,
      webRoot,
      env: {
        PATH: [dirname(process.execPath), '/usr/bin', '/bin'].join(':'),
        HOME: home,
        CODEX_HOME: codexHome,
        TMPDIR: root,
      },
      args: ['--workspace', workspace, '--state-dir', join(root, 'runtime'), '--codex', executable],
    });
    const { origin, controlUrls } = runtime.ready;
    const [alpha, beta] = await Promise.all(
      controlUrls.map((url) => connectController(context, origin, url)),
    );
    const list = await alpha({
      kind: 'request',
      requestId: randomUUID(),
      method: 'Session.list',
      params: {},
    });
    assert.ok('result' in list && 'sessions' in list.result);
    const session = list.result.sessions.find(({ title }) => title === 'Existing history');
    assert.ok(session);
    const { sessionId } = session;
    const subscribe = (client: typeof alpha) =>
      client({
        kind: 'request',
        requestId: randomUUID(),
        method: 'Session.subscribe',
        params: { sessionId },
      });
    const initial = await subscribe(alpha);
    assert.ok(
      'result' in initial && 'view' in initial.result && initial.result.view.kind === 'snapshot',
    );
    const operationId = randomUUID();
    const start: Request = {
      kind: 'request',
      requestId: randomUUID(),
      method: 'Turn.start',
      operationId,
      params: {
        sessionId,
        expectedRevision: initial.result.view.snapshot.revision,
        text: 'Lose confirmation after dispatch',
      },
    };
    const accepted = await alpha(start);
    assert.ok('result' in accepted && 'operationId' in accepted.result);
    assert.equal(accepted.result.operationId, operationId);
    const lookup = async () => {
      const observed = await beta({
        kind: 'request',
        requestId: randomUUID(),
        method: 'Operation.get',
        params: { operationId },
      });
      assert.ok('result' in observed && 'operationId' in observed.result);
      return observed.result;
    };
    let dispatch = await lookup();
    for (
      let attempt = 0;
      attempt < 100 && ['accepted', 'inProgress'].includes(dispatch.status);
      attempt++
    ) {
      await delay(25);
      dispatch = await lookup();
    }
    assert.equal(dispatch.status, 'outcomeUnknown');
    assert.equal(dispatch.details?.sessionId, sessionId);
    const snapshot = await subscribe(beta);
    assert.ok(
      'result' in snapshot && 'view' in snapshot.result && snapshot.result.view.kind === 'snapshot',
    );
    const unknown = snapshot.result.view.snapshot;
    assert.equal(unknown.turn?.status, 'unknown');
    assert.equal(unknown.turn?.turnId, dispatch.details.turnId);
    const duplicate = await beta({ ...start, requestId: randomUUID() });
    assert.ok('result' in duplicate);
    assert.deepEqual(duplicate.result, dispatch);
    const competing = await beta({
      ...start,
      requestId: randomUUID(),
      operationId: randomUUID(),
      params: { sessionId, expectedRevision: unknown.revision, text: 'Competing turn' },
    });
    assert.ok('error' in competing);
    assert.equal(competing.error.details?.reason, 'session_busy');
    const calls = (await readFile(journal, 'utf8')).split('\n');
    assert.equal(calls.filter((call) => call === 'turn/start').length, 1);
    assert.ok(calls.includes('native/unconfirmed-start:native-turn-1'));
  },
);

test(
  'Normal completion wins a pending stop and late native events do not affect the next turn',
  { timeout: 85_000, skip: process.platform === 'win32' },
  async (context) => {
    const { runtime, chromePage, journal } = await bootstrap(context, 'scripted');
    const turns: Turn[] = [];
    const stops: Array<Extract<Request, { method: 'Turn.stop' }>> = [];
    const receiptRequestId = randomUUID();
    const firstStopResult = Promise.withResolvers<Response>();
    let queryFirstStop: ((operationId: string) => void) | undefined;
    const endpoint = new URL('/v1', runtime.ready.origin);
    endpoint.protocol = 'ws:';
    await chromePage.routeWebSocket(endpoint.href, (route) => {
      const socket = route.connectToServer();
      queryFirstStop = (operationId) => {
        const request: Request = {
          kind: 'request',
          requestId: receiptRequestId,
          method: 'Operation.get',
          params: { operationId },
        };
        socket.send(JSON.stringify(request));
      };
      route.onMessage((frame) => {
        const message = decodeControlMessage(Buffer.from(frame));
        if (message.kind === 'request' && message.method === 'Turn.stop') stops.push(message);
        socket.send(frame);
      });
      socket.onMessage((frame) => {
        const message = decodeControlMessage(Buffer.from(frame));
        if (message.kind === 'response' && message.requestId === receiptRequestId) {
          firstStopResult.resolve(message);
          return;
        }
        if (message.kind === 'event' && message.event === 'Session.changed') {
          for (const change of message.data.changes) {
            if (change.kind === 'turn_set') turns.push(change.turn);
          }
        }
        route.send(frame);
      });
    });
    await open(chromePage, runtime.ready.controlUrls[0]);
    await chromePage.getByRole('button', { name: 'Existing history', exact: true }).click();
    const composer = chromePage.getByRole('textbox', { name: '消息', exact: true });
    const submit = chromePage.getByRole('button', { name: '发送消息' });
    const stop = chromePage.getByRole('button', { name: '停止生成' });
    await composer.fill('Complete during stop');
    await submit.click();
    await chromePage.getByText('Fixture turn 1', { exact: true }).waitFor();
    const first = turns.find(({ status }) => status === 'running');
    assert.ok(first);
    await stop.click();
    await stop.waitFor({ state: 'detached' });
    assert.equal(turns.at(-1)?.status, 'completed');
    assert.equal(turns.at(-1)?.turnId, first.turnId);
    assert.ok(queryFirstStop && stops[0]);
    queryFirstStop(stops[0].operationId);
    const queried = await firstStopResult.promise;
    assert.ok('result' in queried && 'operationId' in queried.result);
    const firstStop = queried.result;
    assert.equal(firstStop.operationId, stops[0].operationId);
    assert.equal(firstStop.status, 'failed');
    assert.equal(firstStop.error?.details?.reason, 'turn_already_completed');
    assert.deepEqual(firstStop.details, stops[0].params);

    await composer.fill('Continue after the completion');
    await submit.click();
    await chromePage.getByText('Fixture turn 2', { exact: true }).waitFor();
    const second = turns.at(-1);
    assert.equal(second?.status, 'running');
    assert.notEqual(second.turnId, first.turnId);
    assert.equal(await chromePage.getByText(/Stale fixture output/u).count(), 0);
    await stop.click();
    await stop.waitFor({ state: 'detached' });
    assert.equal(turns.at(-1)?.status, 'stopped');
    assert.equal(turns.at(-1)?.turnId, second.turnId);
    assert.equal(stops.length, 2);
    assert.deepEqual(
      turns
        .filter(({ turnId }) => turnId === first.turnId)
        .slice(-1)
        .map(({ status }) => status),
      ['completed'],
    );
    const nativeStops = (await readFile(journal, 'utf8'))
      .split('\n')
      .filter((entry) => entry.startsWith('native/interrupt:'));
    assert.deepEqual(nativeStops, [
      'native/interrupt:native-turn-1',
      'native/interrupt:native-turn-2',
    ]);
  },
);
