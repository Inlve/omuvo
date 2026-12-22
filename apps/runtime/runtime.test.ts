import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import type { ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { isSessionSnapshot } from '@omuvo/protocol';
import { startRuntime } from './server.ts';

const LEAK_PROOF_PROXY = 'http://127.0.0.1:1';

function eventStream(result: ServerResponse, finish: boolean) {
  const message = {
    id: 'fixture-message',
    type: 'message',
    role: 'assistant',
    status: 'completed',
    content: [{ type: 'output_text', text: 'fixture answer', annotations: [] }],
  };
  const response = {
    id: 'fixture-response',
    object: 'response',
    created_at: 1,
    status: 'completed',
    model: 'fixture',
    output: [message],
    usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
  };
  const send = (payload: object) => result.write('data: ' + JSON.stringify(payload) + '\n\n');
  result.writeHead(200, { 'Content-Type': 'text/event-stream' });
  send({ type: 'response.created', response: { ...response, status: 'in_progress', output: [] } });
  send({
    type: 'response.output_item.added',
    output_index: 0,
    item: { ...message, status: 'in_progress', content: [] },
  });
  send({
    type: 'response.output_text.delta',
    item_id: message.id,
    output_index: 0,
    content_index: 0,
    delta: 'fixture answer',
  });
  if (finish) {
    send({ type: 'response.output_item.done', output_index: 0, item: message });
    send({ type: 'response.completed', response });
    result.end('data: [DONE]\n\n');
  }
}

type Runtime = Awaited<ReturnType<typeof startRuntime>>;
type Snapshot = {
  running: boolean;
  turnId: string | null;
  session: { cwd: string };
  items: { kind: string; text: string }[];
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function record(value: unknown) {
  assert.ok(isRecord(value));
  return value;
}

function decodeSnapshot(value: unknown): Snapshot {
  assert.ok(isSessionSnapshot(value));
  const { running, turnId, session, items } = record(value);
  assert.ok(typeof running === 'boolean');
  assert.ok(turnId === null || typeof turnId === 'string');
  const { cwd } = record(session);
  assert.ok(typeof cwd === 'string');
  assert.ok(Array.isArray(items));
  return {
    running,
    turnId,
    session: { cwd },
    items: items.map((item: unknown) => {
      const { kind, text } = record(item);
      assert.ok(typeof kind === 'string' && typeof text === 'string');
      return { kind, text };
    }),
  };
}

async function authorize(runtime: Runtime) {
  const endpoint = new URL(runtime.url);
  const response = await fetch(endpoint, { redirect: 'manual' });
  assert.equal(response.status, 303);
  const cookie = response.headers.get('set-cookie');
  assert.ok(cookie);
  assert.match(cookie, /HttpOnly; SameSite=Strict/);
  return async (path: string, body?: object) =>
    fetch(new URL(path, endpoint), {
      signal: AbortSignal.timeout(4000),
      headers: {
        Cookie: cookie.split(';')[0],
        ...(body === undefined
          ? {}
          : {
              Origin: endpoint.origin,
              'Content-Type': 'application/json',
            }),
      },
      ...(body === undefined ? {} : { method: 'POST', body: JSON.stringify(body) }),
    });
}

async function snapshot(
  request: Awaited<ReturnType<typeof authorize>>,
  path: string,
  predicate: (state: Snapshot) => unknown,
) {
  const response = await request(path + '/events');
  assert.equal(response.status, 200);
  assert.ok(response.body);
  const stream = response.body.getReader();
  const decoder = new TextDecoder();
  let pending = '';
  try {
    while (true) {
      const { value, done } = await stream.read();
      if (done) assert.fail('SSE ended before matching snapshot');
      pending += decoder.decode(value, { stream: true });
      let end;
      while ((end = pending.indexOf('\n\n')) >= 0) {
        const frame = pending.slice(0, end);
        pending = pending.slice(end + 2);
        if (!frame.startsWith('data: ')) continue;
        const parsed = decodeSnapshot(JSON.parse(frame.slice(6)));
        if (predicate(parsed)) return parsed;
      }
    }
  } finally {
    await stream.cancel().catch(() => {});
  }
}

test(
  'real Codex process with isolated history and a loopback Responses fixture',
  { timeout: 20_000 },
  async () => {
    let turns = 0;
    const { promise: secondTurn, resolve: secondTurnReceived } = Promise.withResolvers<void>();
    const fixture = createServer(async (request, response) => {
      for await (const _chunk of request) {
      }
      if (!request.url?.startsWith('/v1/responses')) return response.writeHead(404).end();
      eventStream(response, ++turns === 1);
      if (turns === 2) secondTurnReceived();
    });
    fixture.listen(0, '127.0.0.1');
    await once(fixture, 'listening');
    const address = fixture.address();
    assert.ok(address && typeof address !== 'string');
    const temp = await mkdtemp(join(tmpdir(), 'omuvo-integration-'));
    const home = join(temp, 'home');
    const nextHome = join(temp, 'next');
    const config = join(temp, 'codex');
    await Promise.all([home, nextHome, config].map((dir) => mkdir(dir)));
    await writeFile(
      join(config, 'config.toml'),
      `
model = "fixture"
model_provider = "fixture"
web_search = "disabled"
check_for_update_on_startup = false
[analytics]
enabled = false
[model_providers.fixture]
name = "Loopback fixture"
base_url = "http://127.0.0.1:${address.port}/v1"
wire_api = "responses"
requires_openai_auth = false
stream_max_retries = 0
request_max_retries = 0
`,
    );
    const env = {
      PATH: process.env.PATH,
      HOME: home,
      CODEX_HOME: config,
      NO_PROXY: '127.0.0.1',
      HTTPS_PROXY: LEAK_PROOF_PROXY,
      HTTP_PROXY: LEAK_PROOF_PROXY,
      ALL_PROXY: LEAK_PROOF_PROXY,
    };
    let runtime: Runtime | undefined;
    try {
      runtime = await startRuntime({ env });
      const anonymous = await fetch(new URL('/api/sessions', runtime.url));
      assert.equal(anonymous.status, 401);
      const request = await authorize(runtime);
      assert.equal((await fetch(runtime.url, { redirect: 'manual' })).status, 401);
      assert.equal(
        (
          await fetch(new URL('/api/sessions', runtime.url), {
            headers: { Origin: 'https://example.invalid' },
          })
        ).status,
        403,
      );
      assert.deepEqual(await (await request('/api/status')).json(), { available: true });
      const created = await request('/api/sessions', {});
      assert.equal(created.status, 201);
      const session = record(await created.json());
      assert.ok(typeof session.cwd === 'string' && typeof session.id === 'string');
      assert.equal(await realpath(session.cwd), await realpath(home));
      const path = '/api/sessions/' + session.id;
      const { sessions } = record(await (await request('/api/sessions')).json());
      assert.ok(
        Array.isArray(sessions) &&
          sessions.some((entry: unknown) => record(entry).id === session.id),
      );
      const send = await request(path + '/send', { text: 'fixture prompt' });
      assert.equal(send.status, 200);
      const finished = await snapshot(
        request,
        path,
        (state) => !state.running && state.items.some((item) => item.text === 'fixture answer'),
      );
      assert.ok(
        finished.items.some((item) => item.kind === 'user' && item.text === 'fixture prompt'),
      );
      await runtime.close();

      runtime = await startRuntime({ env: { ...env, HOME: nextHome } });
      const reconnected = await authorize(runtime);
      const history = decodeSnapshot(await (await reconnected(path)).json());
      assert.equal(await realpath(history.session.cwd), await realpath(home));
      assert.ok(
        history.items.some((item) => item.kind === 'assistant' && item.text === 'fixture answer'),
      );
      assert.equal(
        (await reconnected(path + '/send', { text: 'another fixture prompt' })).status,
        200,
      );
      const running = await snapshot(reconnected, path, (state) => state.running && state.turnId);
      assert.equal(await realpath(running.session.cwd), await realpath(home));
      await secondTurn;
      assert.equal((await reconnected(path + '/send', { text: 'duplicate' })).status, 409);
      assert.equal((await reconnected(path + '/stop', {})).status, 200);
      await snapshot(reconnected, path, (state) => !state.running);
      await runtime.close();

      await rm(home, { recursive: true });
      runtime = await startRuntime({ env: { ...env, HOME: nextHome } });
      const withoutWorkspace = await authorize(runtime);
      const rejected = await withoutWorkspace(path + '/send', {
        text: 'must not leave the original workspace',
      });
      assert.equal(rejected.status, 409);
      assert.equal(record(await rejected.json()).code, 'workspace_missing');
      assert.equal(turns, 2);
    } finally {
      await runtime?.close();
      fixture.closeAllConnections();
      await new Promise<void>((resolve) => fixture.close(() => resolve()));
      await rm(temp, { recursive: true, force: true });
    }
  },
);
