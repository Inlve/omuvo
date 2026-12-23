import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { on, once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer, request } from 'node:http';
import type { ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { setTimeout } from 'node:timers/promises';
import {
  AGENT_PROFILE_STATUS_CAPABILITY,
  SESSION_ACTIVITY_CAPABILITY,
  decodeControlMessage,
} from '../../../packages/protocol/src/v1.ts';
import type {
  Message,
  OperationReceipt,
  Request,
  Response,
} from '../../../packages/protocol/src/v1.ts';

const capabilities = [
  'Operation.get',
  'Session.list',
  'Session.subscribe',
  'Session.create',
  'Turn.start',
];
const proxy = 'http://127.0.0.1:1';
const checkIdle = process.env.OMUVO_TEST_IDLE === '1';

function deferredFixture(response: ServerResponse) {
  const item = {
    id: 'fixture-message',
    type: 'message',
    role: 'assistant',
    status: 'completed',
    content: [{ type: 'output_text', text: 'fixture answer', annotations: [] }],
  };
  const result = {
    id: 'fixture-response',
    object: 'response',
    created_at: 1,
    status: 'completed',
    model: 'fixture',
    output: [item],
    usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
  };
  const send = (payload: object) => response.write('data: ' + JSON.stringify(payload) + '\n\n');
  response.writeHead(200, { 'Content-Type': 'text/event-stream' });
  send({ type: 'response.created', response: { ...result, status: 'in_progress', output: [] } });
  send({
    type: 'response.output_item.added',
    output_index: 0,
    item: { ...item, content: [], status: 'in_progress' },
  });
  send({
    type: 'response.output_text.delta',
    item_id: item.id,
    output_index: 0,
    content_index: 0,
    delta: 'fixture answer',
  });
  return () => {
    send({ type: 'response.output_item.done', output_index: 0, item });
    send({ type: 'response.completed', response: result });
    response.end('data: [DONE]\n\n');
  };
}

function httpStatus(url: string, headers: Record<string, string>): Promise<number | undefined> {
  return new Promise((resolve, reject) => {
    const call = request(url, { headers }, (response) => {
      response.resume();
      resolve(response.statusCode);
    });
    call.on('error', reject);
    call.end();
  });
}

async function redeem(link: string): Promise<string> {
  const response = await fetch(link, { redirect: 'manual' });
  assert.equal(response.status, 303);
  assert.equal(response.headers.get('location'), '/');
  assert.equal(response.headers.get('referrer-policy'), 'no-referrer');
  const cookies = response.headers.getSetCookie();
  assert.equal(cookies.length, 1);
  assert.match(cookies[0], /; Path=\/; HttpOnly; SameSite=Strict$/);
  const cookie = cookies[0].split(';', 1)[0];
  assert.equal((await fetch(link, { redirect: 'manual' })).status, 401);
  return cookie;
}

async function openPeer(origin: string, cookie: string, deadline: AbortSignal) {
  const url = new URL('/v1', origin);
  url.protocol = 'ws:';
  const socket = new WebSocket(url, { headers: { Origin: origin, Cookie: cookie } });
  deadline.addEventListener('abort', () => socket.close(), { once: true });
  const messages = on(socket, 'message', { signal: deadline, close: ['close'] });
  await Promise.race([
    once(socket, 'open', { signal: deadline }),
    once(socket, 'error', { signal: deadline }).then(() => {
      assert.fail('Runtime rejected an authorized WebSocket');
    }),
  ]);
  const next = async (): Promise<Message> => {
    const result = await messages.next();
    assert.ok(!result.done, 'Runtime WebSocket closed');
    const [event] = result.value;
    assert.ok(typeof event.data === 'string');
    return decodeControlMessage(Buffer.from(event.data));
  };
  const wait = async (predicate: (value: Message) => boolean): Promise<Message> => {
    let message = await next();
    while (!predicate(message)) message = await next();
    return message;
  };
  const send = (value: Request) => socket.send(JSON.stringify(value));
  const call = async (value: Request): Promise<Response> => {
    send(value);
    const result = await wait(
      (message) => message.kind === 'response' && message.requestId === value.requestId,
    );
    assert.ok(result.kind === 'response');
    return result;
  };
  const close = async () => {
    if (socket.readyState === WebSocket.CLOSED) return;
    const closed = once(socket, 'close', { signal: deadline });
    socket.close();
    await closed;
  };
  return { call, close, next, send, wait };
}

type Peer = Awaited<ReturnType<typeof openPeer>>;

async function helloResult(peer: Peer, requestedCapabilities = capabilities) {
  const result = await peer.call({
    kind: 'request',
    requestId: 'hello',
    method: 'Protocol.hello',
    params: { supportedVersions: ['1'], requestedCapabilities },
  });
  assert.ok('result' in result && 'capabilities' in result.result);
  return result.result;
}

async function hello(peer: Peer) {
  return (await helloResult(peer)).capabilities;
}

async function launchRuntime(
  args: string[],
  cwd: string,
  env: NodeJS.ProcessEnv,
  deadline: AbortSignal,
) {
  const binary =
    process.env.OMUVO_TEST_RUNTIME ??
    join(
      import.meta.dirname,
      '../../../target/debug',
      process.platform === 'win32' ? 'omuvo-runtime.exe' : 'omuvo-runtime',
    );
  const runtime = spawn(binary, ['--ready-json', ...args], {
    cwd,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const lines = createInterface({ input: runtime.stdout });
  const closed = once(runtime, 'close');
  const stop = async () => {
    lines.close();
    if (runtime.exitCode === null && runtime.signalCode === null) runtime.kill('SIGTERM');
    await closed;
  };
  try {
    const [readyLine] = await Promise.race([
      once(lines, 'line', { signal: deadline }),
      closed.then(() => assert.fail('Rust Runtime exited before reporting readiness')),
    ]);
    const ready: {
      kind: string;
      origin: string;
      controlUrls: string[];
      observeUrl: string;
    } = JSON.parse(readyLine);
    assert.equal(ready.kind, 'omuvo.runtime.ready');
    assert.match(ready.origin, /^http:\/\/127\.0\.0\.1:[0-9]+$/);
    assert.equal(ready.controlUrls.length, 2);
    return { ready, stop };
  } catch (error) {
    await Promise.allSettled([stop()]);
    throw error;
  }
}

async function receipt(peer: Peer, operationId: string): Promise<OperationReceipt> {
  const deadline = Date.now() + 8_000;
  for (let attempt = 1; Date.now() < deadline; attempt++) {
    const response = await peer.call({
      kind: 'request',
      requestId: `query-${operationId}-${attempt}`,
      method: 'Operation.get',
      params: { operationId },
    });
    assert.ok('result' in response && 'operationId' in response.result);
    if (response.result.status !== 'accepted' && response.result.status !== 'inProgress') {
      return response.result;
    }
    await setTimeout(50);
  }
  assert.fail('Runtime did not confirm the expected operation');
}

test(
  'Rust loopback profile status and background activity follow negotiated permissions',
  { timeout: 15_000, skip: process.platform === 'win32' },
  async () => {
    const deadline = AbortSignal.timeout(12_000);
    const temp = await mkdtemp(join(tmpdir(), 'omuvo-profile-loopback-'));
    const executable = join(temp, 'codex-fixture.mjs');
    const journal = join(temp, 'codex-rpc');
    const webRoot = join(temp, 'web');
    const peers: Peer[] = [];
    let stopRuntime: (() => Promise<void>) | undefined;
    try {
      await mkdir(webRoot);
      await writeFile(join(webRoot, 'index.html'), '<!doctype html><title>omuvo fixture</title>');
      const source = await readFile(new URL('./fixtures/core-native.mjs', import.meta.url), 'utf8');
      await writeFile(
        executable,
        source
          .replace('__OMUVO_WORKSPACE__', () => JSON.stringify(temp))
          .replace('__OMUVO_TEST_JOURNAL__', () => JSON.stringify(journal))
          .replace(
            '__OMUVO_HISTORY__',
            JSON.stringify(
              Array.from({ length: 20 }, (_, index) => ({
                id: `history-turn-${index}`,
                status: 'completed',
                items: [
                  { id: `history-item-${index}`, type: 'agentMessage', text: `past ${index}` },
                ],
              })),
            ),
          ),
        { mode: 0o700 },
      );
      const { ready, stop } = await launchRuntime(
        [
          '--workspace',
          temp,
          '--state-dir',
          join(temp, 'runtime'),
          '--web-root',
          webRoot,
          '--codex',
          executable,
          '--claude',
          join(temp, 'missing-claude'),
        ],
        temp,
        { PATH: process.env.PATH, HOME: temp },
        deadline,
      );
      stopRuntime = stop;
      const connect = async (url: string) => {
        const peer = await openPeer(ready.origin, await redeem(url), deadline);
        peers.push(peer);
        return peer;
      };
      const list = async (peer: Peer) => {
        const response = await peer.call({
          kind: 'request',
          requestId: 'list',
          method: 'Session.list',
          params: {},
        });
        assert.ok('result' in response && 'sessions' in response.result);
        return response.result;
      };
      const nativeProfile = { profileId: 'codex', agentKind: 'codex', label: 'Codex' };
      const unavailableProfile = {
        profileId: 'claude',
        agentKind: 'claude',
        label: 'Claude Code',
        available: false,
        capabilities: [],
        historyUnavailable: true,
      };
      const legacy = await connect(ready.controlUrls[0]);
      const legacyHello = await helloResult(legacy, [...capabilities, 'Agent.profiles']);
      assert.deepEqual(legacyHello.capabilities, capabilities);
      assert.deepEqual(legacyHello.profiles, [nativeProfile]);
      assert.ok(!('profileStatus' in legacyHello));
      const legacyList = await list(legacy);
      assert.ok(!('profileStatus' in legacyList));
      assert.equal(legacyList.sessions.length, 1);

      const control = await connect(ready.controlUrls[1]);
      const observerCookie = await redeem(ready.observeUrl);
      const observer = await openPeer(ready.origin, observerCookie, deadline);
      const limited = await openPeer(ready.origin, observerCookie, deadline);
      peers.push(observer, limited);
      const limitedHello = await helloResult(limited, [
        'Session.list',
        SESSION_ACTIVITY_CAPABILITY,
      ]);
      assert.ok(!('activity' in limitedHello));
      assert.ok(!('activity' in legacyHello));
      const readMethods = ['Session.list', 'Session.subscribe', 'Session.unsubscribe'];
      for (const [peer, negotiated] of [
        [control, [...capabilities, 'Session.unsubscribe']],
        [observer, readMethods],
      ] as const) {
        const profileCapabilities =
          peer === observer ? [...negotiated, 'Session.history'] : negotiated;
        const expectedStatus = [
          {
            ...nativeProfile,
            available: true,
            capabilities: profileCapabilities,
            historyUnavailable: false,
          },
          unavailableProfile,
        ];
        const hello = await helloResult(peer, [
          ...capabilities,
          'Session.unsubscribe',
          ...(peer === observer ? ['Session.history'] : []),
          AGENT_PROFILE_STATUS_CAPABILITY,
          SESSION_ACTIVITY_CAPABILITY,
        ]);
        assert.deepEqual(hello.capabilities, profileCapabilities);
        assert.ok(!('profiles' in hello));
        assert.deepEqual(hello.profileStatus, expectedStatus);
        assert.deepEqual(hello.activity, []);
        const result = await list(peer);
        assert.deepEqual(result.profileStatus, expectedStatus);
        assert.deepEqual(result.sessions, legacyList.sessions);
      }
      const denied = await observer.call({
        kind: 'request',
        requestId: 'observer-create',
        method: 'Session.create',
        operationId: 'observer-create',
        params: { profileId: 'codex' },
      });
      assert.ok('error' in denied);
      assert.equal(denied.error.code, 'unsupported_method');
      assert.doesNotMatch(await readFile(journal, 'utf8'), /^thread\/(start|resume)$/mu);

      const { sessionId } = legacyList.sessions[0];
      const subscribed = await control.call({
        kind: 'request',
        requestId: 'preview',
        method: 'Session.subscribe',
        params: { sessionId },
      });
      assert.ok(
        'result' in subscribed &&
          'view' in subscribed.result &&
          subscribed.result.view.kind === 'snapshot',
      );
      const beforeItemId = subscribed.result.view.snapshot.timeline.items[0].itemId;
      const readPage = (peer: Peer) =>
        peer.call({
          kind: 'request',
          requestId: 'history-page',
          method: 'Session.history',
          params: { sessionId, beforeItemId },
        });
      const legacyPage = await readPage(legacy);
      assert.ok('error' in legacyPage);
      assert.equal(legacyPage.error.code, 'unsupported_method');
      const observedPage = await readPage(observer);
      assert.ok('result' in observedPage && 'timeline' in observedPage.result);
      assert.equal(observedPage.result.beforeItemId, beforeItemId);
      assert.equal(observedPage.result.sessionId, sessionId);
      assert.equal(observedPage.result.timeline.items.length, 4);
      assert.deepEqual(
        observedPage.result.timeline.items.map((item) =>
          item.kind === 'assistant' ? item.text : undefined,
        ),
        ['past 0', 'past 1', 'past 2', 'past 3'],
      );
      assert.doesNotMatch(await readFile(journal, 'utf8'), /^thread\/(start|resume)$/mu);
      const unsubscribed = await control.call({
        kind: 'request',
        requestId: 'leave-preview',
        method: 'Session.unsubscribe',
        params: { subscriptionId: subscribed.result.subscriptionId },
      });
      assert.ok('result' in unsubscribed && 'closed' in unsubscribed.result);
      const started = await control.call({
        kind: 'request',
        requestId: 'background',
        method: 'Turn.start',
        operationId: 'background-op',
        params: {
          sessionId,
          expectedRevision: subscribed.result.view.snapshot.revision,
          text: 'late',
        },
      });
      assert.ok('result' in started && 'operationId' in started.result);
      const turnId = started.result.details?.turnId;
      assert.ok(turnId);
      for (const status of ['starting', 'unknown', 'running', 'completed']) {
        assert.deepEqual(await observer.next(), {
          kind: 'event',
          event: 'Session.activity',
          data: { sessionId, turnId, status },
        });
      }
      for (const peer of [legacy, limited]) {
        peer.send({ kind: 'request', requestId: 'barrier', method: 'Session.list', params: {} });
        const next = await peer.next();
        assert.ok(next.kind === 'response');
        assert.equal(next.requestId, 'barrier');
      }
      await observer.close();
      const beforeReconnect = await readFile(journal, 'utf8');
      const reconnected = await openPeer(ready.origin, observerCookie, deadline);
      peers.push(reconnected);
      const restored = await helloResult(reconnected, [
        'Session.list',
        'Session.subscribe',
        SESSION_ACTIVITY_CAPABILITY,
      ]);
      assert.deepEqual(restored.activity, [{ sessionId, turnId, status: 'completed' }]);
      assert.equal(await readFile(journal, 'utf8'), beforeReconnect);
    } finally {
      await Promise.allSettled(peers.map((peer) => peer.close()));
      try {
        await stopRuntime?.();
      } finally {
        await rm(temp, { recursive: true, force: true });
      }
    }
  },
);

test(
  'Rust loopback image dispatch checks negotiated profile, validates PNG and exposes no image body',
  { timeout: 15_000, skip: process.platform === 'win32' },
  async () => {
    const deadline = AbortSignal.timeout(12_000);
    const temp = await mkdtemp(join(tmpdir(), 'omuvo-image-loopback-'));
    const executable = join(temp, 'codex-fixture.mjs');
    const journal = join(temp, 'codex-rpc');
    const webRoot = join(temp, 'web');
    const pngBase64 =
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j17kAAAAASUVORK5CYII=';
    const peers: Peer[] = [];
    let stopRuntime: (() => Promise<void>) | undefined;
    try {
      await mkdir(webRoot);
      await writeFile(join(webRoot, 'index.html'), '<!doctype html><title>omuvo fixture</title>');
      const source = await readFile(new URL('./fixtures/core-native.mjs', import.meta.url), 'utf8');
      await writeFile(
        executable,
        source
          .replace('__OMUVO_WORKSPACE__', () => JSON.stringify(temp))
          .replace('__OMUVO_TEST_JOURNAL__', () => JSON.stringify(journal))
          .replace('__OMUVO_HISTORY__', '[]'),
        { mode: 0o700 },
      );
      for (const nativeImages of [false, true]) {
        const { ready, stop } = await launchRuntime(
          [
            '--workspace',
            temp,
            '--state-dir',
            join(temp, 'runtime'),
            '--web-root',
            webRoot,
            '--codex',
            executable,
          ],
          temp,
          {
            PATH: process.env.PATH,
            HOME: temp,
            OMUVO_TEST_IMAGE_AGENT: nativeImages ? 'omuvo/0.172.0 (fixture)' : 'omuvo/0.171.0',
            OMUVO_TEST_IMAGE_FIXTURE: pngBase64,
          },
          deadline,
        );
        stopRuntime = stop;
        const connect = async (url: string) => {
          const peer = await openPeer(ready.origin, await redeem(url), deadline);
          peers.push(peer);
          return peer;
        };
        const control = await connect(ready.controlUrls[0]);
        const observer = await connect(ready.observeUrl);
        const legacy = await connect(ready.controlUrls[1]);
        const wanted = [...capabilities, AGENT_PROFILE_STATUS_CAPABILITY, 'Turn.startImage'];
        const supported = await helloResult(control, wanted);
        assert.equal(supported.capabilities.includes('Turn.startImage'), nativeImages);
        assert.equal(
          supported.profileStatus?.[0].capabilities.includes('Turn.startImage'),
          nativeImages,
        );
        assert.ok(!(await helloResult(observer, wanted)).capabilities.includes('Turn.startImage'));
        await helloResult(legacy);
        const listed = await control.call({
          kind: 'request',
          method: 'Session.list',
          requestId: 'image-list',
          params: {},
        });
        assert.ok('result' in listed && 'sessions' in listed.result);
        const { sessionId } = listed.result.sessions[0];
        const subscribed = await control.call({
          kind: 'request',
          method: 'Session.subscribe',
          requestId: 'image-subscribe',
          params: { sessionId },
        });
        assert.ok(
          'result' in subscribed &&
            'view' in subscribed.result &&
            subscribed.result.view.kind === 'snapshot',
        );
        const { revision } = subscribed.result.view.snapshot;
        const sendImage = (peer: Peer, encoded: string, id: string) =>
          peer.call({
            kind: 'request',
            method: 'Turn.startImage',
            requestId: id,
            operationId: id,
            params: {
              sessionId,
              expectedRevision: revision,
              text: 'describe fixture',
              pngBase64: encoded,
            },
          });
        for (const peer of nativeImages ? [observer, legacy] : [observer, legacy, control]) {
          const reply = await sendImage(peer, pngBase64, 'denied-image');
          assert.ok('error' in reply);
          assert.equal(reply.error.code, 'unsupported_method');
        }
        assert.doesNotMatch(await readFile(journal, 'utf8'), /^turn\/start$/mu);
        if (nativeImages) {
          const invalid = await sendImage(control, 'Zm9v', 'bad-image');
          assert.ok('error' in invalid);
          assert.equal(invalid.error.code, 'invalid_request');
          const wide = Buffer.from(pngBase64, 'base64');
          wide.writeUInt32BE(2049, 16);
          const oversized = await sendImage(control, wide.toString('base64'), 'oversized-image');
          assert.ok('error' in oversized);
          assert.equal(oversized.error.code, 'invalid_request');
          assert.doesNotMatch(await readFile(journal, 'utf8'), /^turn\/start$/mu);
          const accepted = await sendImage(control, pngBase64, 'accepted-image');
          assert.ok('result' in accepted && 'operationId' in accepted.result);
          const projected = await control.wait(
            (value) =>
              value.kind === 'event' &&
              value.event === 'Session.changed' &&
              value.data.changes.some((change) => change.kind === 'item_upserted'),
          );
          assert.ok(!JSON.stringify(projected).includes(pngBase64));
          assert.ok(JSON.stringify(projected).includes('[Attachment]'));
          const completed = await receipt(control, 'accepted-image');
          assert.equal(completed.status, 'succeeded');
          assert.ok(!JSON.stringify(completed).includes(pngBase64));
          const duplicate = await sendImage(control, pngBase64, 'accepted-image');
          assert.ok('result' in duplicate && 'operationId' in duplicate.result);
          assert.equal(duplicate.result.status, 'succeeded');
          assert.equal((await readFile(journal, 'utf8')).match(/^turn\/start$/gmu)?.length, 1);
        }
        await Promise.all(peers.splice(0).map((peer) => peer.close()));
        await stop();
        stopRuntime = undefined;
      }
    } finally {
      await Promise.allSettled(peers.map((peer) => peer.close()));
      try {
        await stopRuntime?.();
      } finally {
        await rm(temp, { recursive: true, force: true });
      }
    }
  },
);

test(
  'Rust loopback access, native Codex stream resume, and history after Runtime restart',
  { timeout: checkIdle ? 105_000 : 40_000 },
  async () => {
    const deadline = AbortSignal.timeout(checkIdle ? 100_000 : 35_000);
    let modelRequests = 0;
    const pending = Promise.withResolvers<() => void>();
    const fixture = createServer(async (request, response) => {
      for await (const _chunk of request) {
      }
      if (request.method !== 'POST' || !request.url?.startsWith('/v1/responses')) {
        response.writeHead(404).end();
        return;
      }
      modelRequests += 1;
      const finish = deferredFixture(response);
      if (modelRequests === 1) pending.resolve(finish);
      else finish();
    });
    const temp = await mkdtemp(join(tmpdir(), 'omuvo-runtime-loopback-'));
    const home = join(temp, 'home');
    const config = join(home, 'codex');
    const webRoot = join(temp, 'web');
    const state = join(temp, 'runtime');
    await Promise.all([mkdir(config, { recursive: true }), mkdir(webRoot)]);
    await writeFile(join(webRoot, 'index.html'), '<!doctype html><title>omuvo fixture</title>');
    fixture.listen(0, '127.0.0.1');
    await once(fixture, 'listening');
    const address = fixture.address();
    assert.ok(address && typeof address !== 'string');
    await writeFile(
      join(config, 'config.toml'),
      [
        'model = "fixture"',
        'model_provider = "fixture"',
        'web_search = "disabled"',
        'check_for_update_on_startup = false',
        '[analytics]',
        'enabled = false',
        '[model_providers.fixture]',
        'name = "Loopback fixture"',
        'base_url = "http://127.0.0.1:' + address.port + '/v1"',
        'wire_api = "responses"',
        'requires_openai_auth = false',
        'stream_max_retries = 0',
        'request_max_retries = 0',
      ].join('\n'),
    );
    const peers: Peer[] = [];
    const stopRuntimes: (() => Promise<void>)[] = [];
    const launch = async () => {
      const launched = await launchRuntime(
        [
          '--workspace',
          home,
          '--state-dir',
          state,
          '--web-root',
          webRoot,
          '--codex',
          process.env.OMUVO_TEST_CODEX ?? 'codex',
        ],
        home,
        {
          PATH: process.env.PATH,
          SystemRoot: process.env.SystemRoot,
          HOME: home,
          USERPROFILE: home,
          CODEX_HOME: config,
          NO_PROXY: '127.0.0.1',
          HTTPS_PROXY: proxy,
          HTTP_PROXY: proxy,
          ALL_PROXY: proxy,
        },
        deadline,
      );
      stopRuntimes.push(launched.stop);
      return launched;
    };
    try {
      const { ready, stop } = await launch();
      assert.equal(await httpStatus(ready.origin, { Host: 'untrusted.invalid' }), 403);
      assert.equal(await httpStatus(ready.origin, { Origin: 'https://untrusted.invalid' }), 403);
      assert.equal(await httpStatus(ready.origin, {}), 401);
      assert.equal(
        await httpStatus(ready.controlUrls[0], { Origin: 'https://untrusted.invalid' }),
        403,
      );
      const [firstCookie, secondCookie, observerCookie] = await Promise.all(
        [...ready.controlUrls, ready.observeUrl].map(redeem),
      );
      const page = await fetch(ready.origin, { headers: { Cookie: firstCookie } });
      assert.equal(page.status, 200);
      assert.match(page.headers.get('content-security-policy') ?? '', /frame-ancestors 'none'/);
      assert.match(await page.text(), /omuvo fixture/);
      const first = await openPeer(ready.origin, firstCookie, deadline);
      peers.push(first);
      assert.deepEqual(await hello(first), capabilities);
      const created = await first.call({
        kind: 'request',
        method: 'Session.create',
        requestId: 'create',
        operationId: 'create-op',
        params: {},
      });
      assert.ok('result' in created && 'operationId' in created.result);
      const creation =
        created.result.status === 'succeeded' ? created.result : await receipt(first, 'create-op');
      assert.equal(creation.status, 'succeeded');
      assert.ok(creation.details);
      const sessionId = creation.details.sessionId;
      const initial = await first.call({
        kind: 'request',
        requestId: 'initial',
        method: 'Session.subscribe',
        params: { sessionId },
      });
      assert.ok(
        'result' in initial && 'view' in initial.result && initial.result.view.kind === 'snapshot',
      );
      const revision = initial.result.view.snapshot.revision;
      const started = await first.call({
        kind: 'request',
        requestId: 'start',
        method: 'Turn.start',
        operationId: 'start-op',
        params: { sessionId, expectedRevision: revision, text: 'fixture prompt' },
      });
      assert.ok('result' in started && 'operationId' in started.result);
      assert.ok(['accepted', 'inProgress', 'succeeded'].includes(started.result.status));
      const finishModel = await Promise.race([
        pending.promise,
        once(deadline, 'abort').then(() =>
          assert.fail('Codex did not reach the local model fixture'),
        ),
      ]);
      await first.close();
      finishModel();

      const second = await openPeer(ready.origin, secondCookie, deadline);
      peers.push(second);
      assert.deepEqual(await hello(second), capabilities);
      assert.equal((await receipt(second, 'start-op')).status, 'succeeded');
      second.send({
        kind: 'request',
        requestId: 'resume',
        method: 'Session.subscribe',
        params: { sessionId, cursor: initial.result.cursor },
      });
      const resumed = await second.next();
      assert.ok(resumed.kind === 'response' && 'result' in resumed && 'view' in resumed.result);
      assert.equal(resumed.result.view.kind, 'resume');
      assert.equal(resumed.result.seq, initial.result.seq);
      const replayed = await second.next();
      assert.ok(
        replayed.kind === 'event' && replayed.event === 'Session.changed',
        'resume response must precede replay',
      );
      assert.equal(replayed.subscriptionId, resumed.result.subscriptionId);
      assert.equal(BigInt(replayed.seq), BigInt(resumed.result.seq) + 1n);
      await second.wait(
        (message) =>
          message.kind === 'event' &&
          message.event === 'Session.changed' &&
          message.data.changes.some(
            (change) => change.kind === 'turn_set' && change.turn.status === 'completed',
          ),
      );
      assert.equal(modelRequests, 1);

      const observer = await openPeer(ready.origin, observerCookie, deadline);
      peers.push(observer);
      assert.deepEqual(await hello(observer), ['Session.list', 'Session.subscribe']);
      const observed = await observer.call({
        kind: 'request',
        requestId: 'observe',
        method: 'Session.subscribe',
        params: { sessionId },
      });
      assert.ok(
        'result' in observed &&
          'view' in observed.result &&
          observed.result.view.kind === 'snapshot',
      );
      const snapshot = observed.result.view.snapshot;
      assert.equal(snapshot.turn?.status, 'completed');
      assert.ok(
        snapshot.timeline.items.some(
          (item) => item.kind === 'assistant' && item.text === 'fixture answer',
        ),
      );
      const denied = await observer.call({
        kind: 'request',
        requestId: 'observe-write',
        method: 'Turn.start',
        operationId: 'observe-op',
        params: { sessionId, expectedRevision: snapshot.revision, text: 'observer cannot send' },
      });
      assert.ok('error' in denied);
      assert.ok(['forbidden', 'unsupported_method'].includes(denied.error.code));
      assert.equal(modelRequests, 1);

      let completedTurnId = snapshot.turn?.turnId;
      if (checkIdle) {
        await setTimeout(65_000, undefined, { signal: deadline });
        const restarted = await second.call({
          kind: 'request',
          requestId: 'start-after-idle',
          method: 'Turn.start',
          operationId: 'start-after-idle-op',
          params: {
            sessionId,
            expectedRevision: snapshot.revision,
            text: 'fixture prompt after idle',
          },
        });
        assert.ok('result' in restarted, JSON.stringify('error' in restarted && restarted.error));
        const nextTurn = await receipt(second, 'start-after-idle-op');
        assert.equal(nextTurn.status, 'succeeded', JSON.stringify(nextTurn.error));
        const nextTurnId = nextTurn.details?.turnId;
        assert.ok(nextTurnId);
        assert.notEqual(nextTurnId, completedTurnId);
        await observer.wait(
          (message) =>
            message.kind === 'event' &&
            message.event === 'Session.changed' &&
            message.data.changes.some(
              (change) =>
                change.kind === 'turn_set' &&
                change.turn.turnId === nextTurnId &&
                change.turn.status === 'completed',
            ),
        );
        completedTurnId = nextTurnId;
      }

      await Promise.all([second.close(), observer.close()]);
      await stop();
      const restarted = await launch();
      const afterRestart = await openPeer(
        restarted.ready.origin,
        await redeem(restarted.ready.controlUrls[0]),
        deadline,
      );
      peers.push(afterRestart);
      assert.deepEqual(await hello(afterRestart), capabilities);
      const historical = await afterRestart.call({
        kind: 'request',
        requestId: 'history-after-restart',
        method: 'Session.subscribe',
        params: { sessionId, cursor: initial.result.cursor },
      });
      assert.ok(
        'result' in historical &&
          'view' in historical.result &&
          historical.result.view.kind === 'snapshot',
      );
      assert.equal(historical.result.view.resetReason, 'epoch_changed');
      const history = historical.result.view.snapshot;
      assert.equal(history.session.sessionId, sessionId);
      assert.equal(history.turn?.status, 'completed');
      assert.equal(history.turn?.turnId, completedTurnId);
      assert.ok(
        history.timeline.items.some(
          (item) => item.kind === 'user' && item.text === 'fixture prompt',
        ),
      );
      assert.ok(
        history.timeline.items.some(
          (item) => item.kind === 'assistant' && item.text === 'fixture answer',
        ),
      );
      if (checkIdle) {
        assert.ok(
          history.timeline.items.some(
            (item) => item.kind === 'user' && item.text === 'fixture prompt after idle',
          ),
        );
      }
      assert.equal(modelRequests, checkIdle ? 2 : 1);
    } finally {
      await Promise.allSettled(peers.map((peer) => peer.close()));
      await Promise.allSettled(stopRuntimes.map((stop) => stop()));
      fixture.closeAllConnections();
      await new Promise<void>((resolve) => fixture.close(() => resolve()));
      await rm(temp, { recursive: true, force: true });
    }
  },
);
