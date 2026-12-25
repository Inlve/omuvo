import assert from 'node:assert/strict';
import { setTimeout as delay } from 'node:timers/promises';
import { test } from 'node:test';
import type {
  AgentProfile,
  Capability,
  ProfileStatus,
  Request,
  ResponseResult,
  SessionActivity,
  SessionHistoryResult,
  SessionSnapshot,
  TimelineItem,
} from '@omuvo/protocol/v1';

import { RequestError, RuntimeClient, type SubscriptionState } from '../src/index.ts';

class FakeSocket {
  readyState = 0;
  bufferedAmount = 0;
  onopen?: () => void;
  onclose?: () => void;
  onerror?: () => void;
  onmessage?: (event: { data: string }) => void;
  writes: Request[] = [];

  open() {
    this.readyState = 1;
    this.onopen?.();
  }

  send(frame: string) {
    this.writes.push(JSON.parse(frame));
  }

  close() {
    this.readyState = 3;
    this.onclose?.();
  }

  emit(frame: object) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }

  result(request: Request, result: ResponseResult) {
    this.emit({ kind: 'response', requestId: request.requestId, result });
  }
}

async function waitFor<Value>(poll: () => Value | undefined): Promise<Value> {
  for (let attempt = 0; attempt < 200; attempt += 1) {
    const value = poll();
    if (value !== undefined) return value;
    await delay(1);
  }
  throw new Error('fixture timed out');
}

function makeClient() {
  const sockets: FakeSocket[] = [];
  return {
    sockets,
    client: new RuntimeClient({
      createSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      requestTimeoutMs: 500,
      recoveryTimeoutMs: 1_000,
      retryDelayMs: 1,
    }),
  };
}

async function handshake(
  socket: FakeSocket,
  capabilities: Capability[],
  profiles?: AgentProfile[],
  profileStatus?: ProfileStatus[],
  activity?: SessionActivity[],
) {
  socket.open();
  const hello = await waitFor(() => socket.writes.shift());
  if (hello.method !== 'Protocol.hello') assert.fail('expected Protocol.hello');
  assert.ok(hello.params.requestedCapabilities.includes('Agent.profiles'));
  assert.ok(hello.params.requestedCapabilities.includes('Agent.profileStatus'));
  assert.ok(hello.params.requestedCapabilities.includes('Session.activity'));
  assert.ok(hello.params.requestedCapabilities.includes('Session.model'));
  assert.ok(hello.params.requestedCapabilities.includes('Session.history'));
  assert.ok(hello.params.requestedCapabilities.includes('Agent.inspect'));
  assert.ok(hello.params.requestedCapabilities.includes('Workbench.read'));
  assert.ok(hello.params.requestedCapabilities.includes('Workbench.save'));
  socket.result(hello, {
    version: '1',
    capabilities,
    limits: { maxControlMessageBytes: 65_536 },
    profiles,
    profileStatus,
    activity,
  });
}

test('workbench reads and clears with the current revision without an operation receipt', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Workbench.read', 'Workbench.save']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));

  const read = client.readWorkbench();
  const readRequest = await waitFor(() => socket.writes.shift());
  assert.equal(readRequest.method, 'Workbench.read');
  assert.deepEqual(readRequest.params, {});
  socket.result(readRequest, { revision: 'one' });
  assert.deepEqual(await read, { revision: 'one' });

  const save = client.saveWorkbench({ expectedRevision: 'one' });
  const saveRequest = await waitFor(() => socket.writes.shift());
  assert.equal(saveRequest.method, 'Workbench.save');
  assert.equal('operationId' in saveRequest, false);
  assert.deepEqual(saveRequest.params, { expectedRevision: 'one' });
  socket.result(saveRequest, { revision: 'two' });
  assert.deepEqual(await save, { revision: 'two' });
});

test('workbench unavailable or stale writes do not retry or query receipts', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Workbench.read', 'Workbench.save', 'Operation.get']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  for (const error of [
    { code: 'conflict', details: { reason: 'stale_revision' } },
    { code: 'unavailable' },
  ]) {
    const attempt = client.saveWorkbench({ expectedRevision: 'one' });
    const request = await waitFor(() => socket.writes.shift());
    socket.emit({ kind: 'response', requestId: request.requestId, error });
    await assert.rejects(attempt, { code: error.code });
    assert.equal(socket.writes.length, 0);
  }
  socket.close();
  const replacement = await waitFor(() => sockets[1]);
  await handshake(replacement, ['Workbench.read']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  await assert.rejects(client.saveWorkbench({ expectedRevision: 'one' }), {
    code: 'unsupported_method',
  });
  assert.equal(replacement.writes.length, 0);
});

test('inspection reads only the requested profile and does not grant model actions', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Agent.inspect']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  assert.equal(socket.writes.length, 0);

  const pending = client.inspect('profile');
  const request = await waitFor(() => socket.writes.shift());
  if (request.method !== 'Agent.inspect') assert.fail('expected Agent.inspect');
  assert.deepEqual(request.params, { profileId: 'profile' });
  assert.equal('operationId' in request, false);
  const result = {
    profileId: 'profile',
    policy: 'read_only',
    tools: true,
    mcp: false,
    skills: false,
    commands: [],
    models: [],
    modelStatus: 'unsupported',
  } as const;
  socket.result(request, { ...result, commands: [], models: [] });
  assert.deepEqual(await pending, result);

  const mismatched = client.inspect('missing');
  socket.result(await waitFor(() => socket.writes.shift()), {
    ...result,
    commands: [],
    models: [],
  });
  await assert.rejects(mismatched, { code: 'invalid_response' });
  await assert.rejects(
    client.startTurn({ sessionId: 's', expectedRevision: 'rev', text: 'hello', model: 'model-a' }),
    { code: 'unsupported_method' },
  );
});

test('model and effort overrides require negotiated inspection support', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start', 'Turn.startImage']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  const params = {
    sessionId: 's',
    expectedRevision: 'rev',
    text: 'hello',
    model: 'model-a',
    effort: 'low',
  };
  await assert.rejects(client.startTurn(params), { code: 'unsupported_method' });
  await assert.rejects(client.startImage({ ...params, pngBase64: 'YQ==' }), {
    code: 'unsupported_method',
  });
  assert.equal(socket.writes.length, 0);
});

test('passes selected model and effort through without changing the turn receipt', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Agent.inspect', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  const params = {
    sessionId: 's',
    expectedRevision: 'rev',
    text: 'hello',
    model: 'model-a',
    effort: 'low',
  };
  const pending = client.startTurn(params);
  const request = await waitFor(() => socket.writes.shift());
  if (request.method !== 'Turn.start') assert.fail('expected Turn.start');
  assert.deepEqual(request.params, params);
  socket.result(request, {
    operationId: request.operationId,
    status: 'succeeded',
    queryUntil: '2032-02-29T01:00:00.000Z',
    details: { sessionId: 's', turnId: 't' },
  });
  assert.equal((await pending).details?.turnId, 't');
});

test('history is a stateless read and verifies the response session and anchor', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Session.history']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));

  const page = client.history('s', 'current');
  const request = await waitFor(() => socket.writes.shift());
  assert.equal(request.method, 'Session.history');
  assert.deepEqual(request.params, { sessionId: 's', beforeItemId: 'current' });
  assert.equal('operationId' in request, false);
  const result: SessionHistoryResult = {
    sessionId: 's',
    beforeItemId: 'current',
    timeline: { items: [], earlier: 'none' },
  };
  socket.result(request, result);
  assert.deepEqual(await page, result);

  for (const wrong of [{ sessionId: 'other' }, { beforeItemId: 'other' }]) {
    const read = client.history('s', 'current');
    const pending = await waitFor(() => socket.writes.shift());
    socket.result(pending, { ...result, ...wrong });
    await assert.rejects(read, { code: 'invalid_response' });
  }
});

test('history does not send a request to a legacy runtime', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Session.subscribe']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  await assert.rejects(client.history('s', 'current'), { code: 'unsupported_method' });
  assert.equal(socket.writes.length, 0);
});

test('image turns use their negotiated method and return the associated receipt', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start', 'Turn.startImage']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));

  const params = { sessionId: 's', expectedRevision: 'rev', text: 'describe', pngBase64: 'YQ==' };
  const pending = client.startImage(params);
  const request = await waitFor(() => socket.writes.shift());
  if (request.method !== 'Turn.startImage') assert.fail('expected Turn.startImage');
  assert.deepEqual(request.params, params);
  socket.result(request, {
    operationId: request.operationId,
    status: 'succeeded',
    queryUntil: '2032-02-29T01:00:00.000Z',
    details: { sessionId: 's', turnId: 't' },
  });
  assert.equal((await pending).operationId, request.operationId);
});

test('continuation sends one revision-bound write and checks a pending receipt by reading', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.continueAfterUnknown']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));

  const params = { sessionId: 's', previousTurnId: 'old', expectedRevision: 'rev', text: 'new' };
  const pending = client.continueAfterUnknown(params);
  const request = await waitFor(() => socket.writes.shift());
  if (request.method !== 'Turn.continueAfterUnknown') assert.fail('expected explicit continuation');
  assert.deepEqual(request.params, params);
  const receipt = {
    operationId: request.operationId,
    queryUntil: '2032-02-29T01:00:00.000Z',
    details: { sessionId: 's', turnId: 'next' },
  };
  socket.result(request, { ...receipt, status: 'accepted' });

  const read = await waitFor(() => socket.writes.shift());
  assert.equal(read.method, 'Operation.get');
  assert.deepEqual(read.params, { operationId: request.operationId });
  assert.equal('operationId' in read, false);
  socket.result(read, { ...receipt, status: 'succeeded' });
  assert.deepEqual(await pending, { ...receipt, status: 'succeeded' });
  assert.equal(socket.writes.length, 0);
});

test('continuation does not fall back to a normal turn on a legacy runtime', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));

  await assert.rejects(
    client.continueAfterUnknown({
      sessionId: 's',
      previousTurnId: 'old',
      expectedRevision: 'rev',
      text: 'new',
    }),
    { code: 'unsupported_method' },
  );
  assert.equal(socket.writes.length, 0);
});

test('image turns do not fall back to a text turn on a legacy runtime', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  await assert.rejects(
    client.startImage({
      sessionId: 's',
      expectedRevision: 'rev',
      text: 'describe',
      pngBase64: 'YQ==',
    }),
    { code: 'unsupported_method' },
  );
  assert.equal(socket.writes.length, 0);
});

test('activity changes update the initial snapshot and reconnect replaces it', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  const running: SessionActivity = { sessionId: 'live', turnId: 'turn', status: 'running' };
  const methods: Capability[] = ['Session.list', 'Session.subscribe'];
  client.connect();
  await handshake(sockets[0], methods, undefined, undefined, [running]);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  assert.deepEqual(client.state.activity, [running]);
  sockets[0].emit({
    kind: 'event',
    event: 'Session.activity',
    data: { ...running, attention: 'approval' },
  });
  assert.equal(client.state.activity?.[0]?.attention, 'approval');
  sockets[0].close();
  assert.equal(client.state.activity, undefined);
  const replacement = await waitFor(() => sockets[1]);
  await handshake(replacement, methods, undefined, undefined, [
    { ...running, status: 'completed' },
  ]);
  const reconnected = await waitFor(() =>
    client.state.status === 'ready' ? client.state : undefined,
  );
  assert.equal(reconnected.activity?.[0]?.status, 'completed');
  replacement.emit({ kind: 'event', event: 'Session.activity', data: { sessionId: 'live' } });
  assert.deepEqual(client.state.activity, []);
});

test('rapid switches hold wire slots through late rejection and release', async (context) => {
  context.mock.timers.enable({ apis: ['setTimeout'] });
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Session.subscribe', 'Session.unsubscribe']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  for (let index = 0; index < 12; index++) client.subscribe(`obsolete-${index}`, () => {})();
  client.subscribe('session', () => {});
  assert.equal(socket.writes.length, 8);
  const requests = socket.writes.splice(0);
  context.mock.timers.tick(501);
  socket.emit({ kind: 'response', requestId: requests[0].requestId, error: { code: 'not_found' } });
  const subscribe = await waitFor(() => socket.writes.shift());
  if (subscribe.method !== 'Session.subscribe') assert.fail('expected subscription');
  assert.equal(subscribe.params.sessionId, 'session');
  assert.equal(sockets.length, 1);
  socket.result(requests[1], {
    subscriptionId: 'obsolete',
    epoch: 'epoch',
    seq: '0',
    cursor: 'cursor',
    view: { kind: 'snapshot', snapshot },
  });
  const unsubscribe = await waitFor(() => socket.writes.shift());
  assert.equal(unsubscribe.method, 'Session.unsubscribe');
  socket.result(unsubscribe, { subscriptionId: 'obsolete', closed: true });
});

test('refreshes negotiated profile status and preserves partial history warnings across pages', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  const codex: ProfileStatus = {
    profileId: 'codex',
    agentKind: 'codex',
    label: 'Codex',
    available: true,
    historyUnavailable: false,
    capabilities: ['Session.list'],
  };
  const claude = { ...codex, profileId: 'claude', agentKind: 'claude', label: 'Claude Code' };
  const observed: (readonly string[])[] = [];
  client.watchState(({ profileStatus }) => {
    if (profileStatus)
      observed.push(
        profileStatus
          .filter(({ historyUnavailable }) => historyUnavailable)
          .map(({ profileId }) => profileId),
      );
  });
  client.connect();
  await handshake(sockets[0], ['Session.list'], undefined, [codex, claude]);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));

  const list = async (profileStatus: ProfileStatus[], cursor?: string) => {
    const result = client.list(cursor ? { cursor } : {});
    const request = await waitFor(() => sockets[0].writes.shift());
    assert.equal(request.method, 'Session.list');
    sockets[0].result(request, { sessions: [], profileStatus });
    await result;
  };
  await list([{ ...codex, historyUnavailable: true }, claude]);
  await list(
    [codex, { ...claude, historyUnavailable: true, available: false, capabilities: [] }],
    'next',
  );
  assert.equal(client.state.profileStatus?.[1].available, false);
  assert.ok(Object.isFrozen(client.state.profileStatus?.[1].capabilities));
  await list([codex, claude]);
  assert.deepEqual(observed, [[], ['codex'], ['codex', 'claude'], []]);
});

test('a legacy Runtime can list conversations without profile status', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  await handshake(sockets[0], ['Session.list']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  const result = client.list();
  const request = await waitFor(() => sockets[0].writes.shift());
  sockets[0].result(request, { sessions: [] });
  assert.equal((await result).profileStatus, undefined);
  assert.equal(client.state.profileStatus, undefined);
});

test('discovers native profiles and sends the selected profile ID on create', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  const profiles = [
    { profileId: 'codex', agentKind: 'codex', label: 'Codex' },
    { profileId: 'claude', agentKind: 'claude', label: 'Claude Code' },
  ];
  client.connect();
  await handshake(sockets[0], ['Operation.get', 'Session.create'], profiles);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  assert.deepEqual(client.state.profiles, profiles);

  const operation = client.create({ profileId: 'claude' });
  const create = await waitFor(() => sockets[0].writes.shift());
  if (create.method !== 'Session.create') assert.fail('expected Session.create');
  assert.deepEqual(create.params, { profileId: 'claude' });
  sockets[0].result(create, {
    operationId: create.operationId,
    status: 'succeeded',
    queryUntil: '2030-01-01T00:00:00.000Z',
    details: { sessionId: 'claude-session' },
  });
  assert.equal((await operation).details?.sessionId, 'claude-session');

  sockets[0].close();
  await waitFor(() => sockets[1]);
  assert.equal(client.state.profiles, undefined);
  await handshake(sockets[1], ['Operation.get', 'Session.create'], profiles.slice(0, 1));
  const reconnected = await waitFor(() =>
    client.state.status === 'ready' ? client.state : undefined,
  );
  assert.deepEqual(reconnected.profiles, profiles.slice(0, 1));
});

const conversation = {
  sessionId: 'session',
  profileId: 'profile',
  title: 'Example',
  agentKind: 'codex',
  archived: false,
};

const item: TimelineItem = {
  itemId: 'item-a',
  turnId: 'turn-a',
  kind: 'assistant',
  text: 'Initial ',
  status: 'streaming',
  truncated: false,
};

const snapshot: SessionSnapshot = {
  session: conversation,
  revision: 'revision-a',
  timeline: { items: [item], earlier: 'none' },
  interactions: [],
  turn: { turnId: 'turn-a', status: 'running' },
};

test('negotiates capabilities and blocks a write from an observer', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Session.list']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  await assert.rejects(client.create(), { code: 'unsupported_method' });
  assert.deepEqual(socket.writes, []);

  const list = client.list();
  const request = await waitFor(() => socket.writes.shift());
  assert.equal(request.method, 'Session.list');
  socket.result(request, { sessions: [conversation] });
  assert.deepEqual((await list).sessions, [conversation]);
});

test('applies trim, upsert and append atomically and replays from the last valid cursor', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  let latest: SubscriptionState = { status: 'loading' };
  const release = client.subscribe('session', (state) => {
    latest = state;
  });
  client.connect();
  const [first] = sockets;
  await handshake(first, ['Session.subscribe', 'Session.unsubscribe']);
  const subscribe = await waitFor(() => first.writes.shift());
  assert.equal(subscribe.method, 'Session.subscribe');
  first.result(subscribe, {
    subscriptionId: 'first',
    epoch: 'epoch',
    seq: '9007199254740992',
    cursor: 'c0',
    view: { kind: 'snapshot', snapshot },
  });
  await waitFor(() => (latest.status === 'ready' ? latest : undefined));
  const nextItem = { ...item, itemId: 'item-b', text: 'Replayed' };
  first.emit({
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'first',
    epoch: 'epoch',
    seq: '9007199254740993',
    cursor: 'c1',
    data: {
      sessionId: 'session',
      changes: [
        { kind: 'timeline_trimmed', itemIds: ['item-a'], earlier: 'omitted' },
        { kind: 'item_upserted', item: nextItem },
        { kind: 'item_text_appended', itemId: 'item-b', text: '!', truncated: false },
      ],
    },
  });
  assert.deepEqual(latest.snapshot?.timeline, {
    earlier: 'omitted',
    items: [{ ...nextItem, text: 'Replayed!' }],
  });

  first.emit({
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'first',
    epoch: 'epoch',
    seq: '9007199254740994',
    cursor: 'bad',
    data: {
      sessionId: 'session',
      changes: [
        { kind: 'item_text_appended', itemId: 'item-b', text: 'discard this', truncated: false },
        { kind: 'item_text_appended', itemId: 'missing', text: 'invalid', truncated: false },
      ],
    },
  });
  assert.equal(latest.status, 'reconnecting');
  assert.equal(latest.snapshot?.timeline.items[0]?.text, 'Replayed!');

  const second = await waitFor(() => sockets[1]);
  await handshake(second, ['Session.subscribe', 'Session.unsubscribe']);
  const resume = await waitFor(() => second.writes.shift());
  assert.deepEqual(resume.params, { sessionId: 'session', cursor: 'c1' });
  second.result(resume, {
    subscriptionId: 'second',
    epoch: 'epoch',
    seq: '9007199254740993',
    cursor: 'c1',
    view: { kind: 'resume' },
  });
  await waitFor(() => (latest.status === 'ready' ? latest : undefined));
  second.emit({
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'first',
    epoch: 'epoch',
    seq: '9007199254740994',
    cursor: 'stale',
    data: {
      sessionId: 'session',
      changes: [{ kind: 'item_text_appended', itemId: 'item-b', text: 'stale', truncated: false }],
    },
  });
  second.emit({
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'second',
    epoch: 'epoch',
    seq: '9007199254740994',
    cursor: 'c2',
    data: {
      sessionId: 'session',
      changes: [
        { kind: 'item_text_appended', itemId: 'item-b', text: ' resumed', truncated: false },
      ],
    },
  });
  assert.equal(latest.snapshot?.timeline.items[0]?.text, 'Replayed! resumed');

  const otherRelease = client.subscribe('session', (state) => assert.equal(state.status, 'ready'));
  release();
  assert.deepEqual(second.writes, []);
  otherRelease();
  const unsubscribe = await waitFor(() => second.writes.shift());
  assert.equal(unsubscribe.method, 'Session.unsubscribe');
  assert.deepEqual(unsubscribe.params, { subscriptionId: 'second' });
  second.result(unsubscribe, { subscriptionId: 'second', closed: true });
});

test('recovers a lost write receipt by querying the exact operation ID without resending', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [first] = sockets;
  await handshake(first, ['Operation.get', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  const operation = client.startTurn({
    sessionId: 'session',
    expectedRevision: 'revision-a',
    text: 'hello',
  });
  const write = await waitFor(() => first.writes.shift());
  assert.equal(write.method, 'Turn.start');
  first.close();
  const second = await waitFor(() => sockets[1]);
  await handshake(second, ['Operation.get', 'Turn.start']);
  const query = await waitFor(() => second.writes.shift());
  assert.equal(query.method, 'Operation.get');
  assert.deepEqual(query.params, { operationId: write.operationId });
  const receipt: ResponseResult = {
    operationId: write.operationId,
    status: 'succeeded',
    details: { sessionId: 'session', turnId: 'turn-new' },
    queryUntil: new Date(Date.now() + 60_000).toISOString(),
  };
  second.result(query, receipt);
  assert.deepEqual(await operation, receipt);
  assert.deepEqual(second.writes, []);
});

test('returns definite write rejections without querying a receipt', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  for (const code of ['resource_exhausted', 'conflict']) {
    const operation = client.startTurn({
      sessionId: 'session',
      expectedRevision: 'revision-a',
      text: 'draft',
    });
    const write = await waitFor(() => socket.writes.shift());
    assert.equal(write.method, 'Turn.start');
    socket.emit({
      kind: 'response',
      requestId: write.requestId,
      error: { code, message: 'declined' },
    });
    await assert.rejects(operation, { code, message: 'declined', operationId: undefined });
    assert.deepEqual(socket.writes, []);
  }
});

test('queries the original write when a server error leaves its outcome uncertain', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  for (const code of ['unavailable', 'internal_error']) {
    const operation = client.startTurn({
      sessionId: 'session',
      expectedRevision: 'revision-a',
      text: 'draft',
    });
    const write = await waitFor(() => socket.writes.shift());
    assert.equal(write.method, 'Turn.start');
    socket.emit({ kind: 'response', requestId: write.requestId, error: { code } });
    const query = await waitFor(() => socket.writes.shift());
    assert.equal(query.method, 'Operation.get');
    assert.equal(query.params.operationId, write.operationId);
    socket.result(query, {
      operationId: write.operationId,
      status: 'outcomeUnknown',
      queryUntil: new Date(Date.now() + 60_000).toISOString(),
      details: { sessionId: 'session', turnId: 'turn-new' },
    });
    assert.equal((await operation).status, 'outcomeUnknown');
    assert.deepEqual(socket.writes, []);
  }
});

test('releases a late abandoned subscription without interrupting the current view', async (context) => {
  context.mock.timers.enable({ apis: ['setTimeout'] });
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Session.subscribe', 'Session.unsubscribe']);
  const abandon = client.subscribe('old-session', () => {});
  const abandoned = await waitFor(() => socket.writes.shift());
  assert.equal(abandoned.method, 'Session.subscribe');
  abandon();

  let latest: SubscriptionState = { status: 'loading' };
  client.subscribe('session', (state) => {
    latest = state;
  });
  const current = await waitFor(() => socket.writes.shift());
  assert.equal(current.method, 'Session.subscribe');
  socket.result(current, {
    subscriptionId: 'current',
    epoch: 'epoch',
    seq: '0',
    cursor: 'current-cursor',
    view: { kind: 'snapshot', snapshot },
  });
  await waitFor(() => (latest.status === 'ready' ? latest : undefined));

  context.mock.timers.tick(501);
  socket.result(abandoned, {
    subscriptionId: 'abandoned',
    epoch: 'epoch',
    seq: '0',
    cursor: 'old-cursor',
    view: {
      kind: 'snapshot',
      snapshot: { ...snapshot, session: { ...conversation, sessionId: 'old-session' } },
    },
  });
  const unsubscribe = await waitFor(() => socket.writes.shift());
  assert.equal(unsubscribe.method, 'Session.unsubscribe');
  assert.deepEqual(unsubscribe.params, { subscriptionId: 'abandoned' });
  socket.result(unsubscribe, { subscriptionId: 'abandoned', closed: true });
  socket.emit({
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'current',
    epoch: 'epoch',
    seq: '1',
    cursor: 'current-advanced',
    data: {
      sessionId: 'session',
      changes: [
        { kind: 'item_text_appended', itemId: item.itemId, text: 'still live', truncated: false },
      ],
    },
  });
  const first = latest.snapshot?.timeline.items[0];
  assert.ok(first && 'text' in first);
  assert.equal(first.text, 'Initial still live');
  assert.equal(client.state.status, 'ready');
  assert.equal(sockets.length, 1);

  const releaseMissing = client.subscribe('missing-response', () => {});
  const missing = await waitFor(() => socket.writes.shift());
  assert.equal(missing.method, 'Session.subscribe');
  releaseMissing();
  context.mock.timers.tick(500);
  assert.equal(client.state.status, 'ready');
  context.mock.timers.tick(500);
  assert.equal(latest.status, 'reconnecting');
  context.mock.timers.tick(1);
  const reconnected = await waitFor(() => sockets[1]);
  await handshake(reconnected, ['Session.subscribe', 'Session.unsubscribe']);
  const resume = await waitFor(() => reconnected.writes.shift());
  assert.equal(resume.method, 'Session.subscribe');
  assert.deepEqual(resume.params, { sessionId: 'session', cursor: 'current-advanced' });
});

test('requests a fresh snapshot when a sequence gap is followed by cursor rejection', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  let latest: SubscriptionState = { status: 'loading' };
  client.subscribe('session', (state) => {
    latest = state;
  });
  client.connect();
  const [first] = sockets;
  await handshake(first, ['Session.subscribe', 'Session.unsubscribe']);
  first.result(await waitFor(() => first.writes.shift()), {
    subscriptionId: 'first',
    epoch: 'old',
    seq: '2',
    cursor: 'previous',
    view: { kind: 'snapshot', snapshot },
  });
  await waitFor(() => (latest.status === 'ready' ? latest : undefined));
  first.emit({
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'first',
    epoch: 'old',
    seq: '4',
    cursor: 'gap',
    data: {
      sessionId: 'session',
      changes: [
        { kind: 'item_text_appended', itemId: item.itemId, text: 'extra', truncated: false },
      ],
    },
  });
  assert.equal(latest.status, 'reconnecting');
  assert.deepEqual(latest.snapshot, snapshot);

  const second = await waitFor(() => sockets[1]);
  await handshake(second, ['Session.subscribe', 'Session.unsubscribe']);
  const resume = await waitFor(() => second.writes.shift());
  assert.deepEqual(resume.params, { sessionId: 'session', cursor: 'previous' });
  second.emit({
    kind: 'response',
    requestId: resume.requestId,
    error: { code: 'invalid_request', details: { reason: 'invalid_cursor' } },
  });
  const fresh = await waitFor(() => second.writes.shift());
  assert.deepEqual(fresh.params, { sessionId: 'session' });
  const newSnapshot = { ...snapshot, revision: 'revision-reset' };
  second.result(fresh, {
    subscriptionId: 'second',
    epoch: 'new',
    seq: '0',
    cursor: 'fresh',
    view: { kind: 'snapshot', snapshot: newSnapshot },
  });
  await waitFor(() => (latest.status === 'ready' ? latest : undefined));
  assert.deepEqual(latest.snapshot, newSnapshot);
});

test('closed connection leaves a dispatched write uncertain', async (context) => {
  const { client, sockets } = makeClient();
  context.after(() => client.close());
  client.connect();
  const [socket] = sockets;
  await handshake(socket, ['Operation.get', 'Turn.start']);
  await waitFor(() => (client.state.status === 'ready' ? client.state : undefined));
  const operation = client.startTurn({
    sessionId: 'session',
    expectedRevision: 'revision-a',
    text: 'hello',
  });
  const write = await waitFor(() => socket.writes.shift());
  assert.equal(write.method, 'Turn.start');
  client.close();
  await assert.rejects(operation, (error: unknown) => {
    assert.ok(error instanceof RequestError);
    assert.equal(error.code, 'outcome_unknown');
    assert.equal(error.operationId, write.operationId);
    return true;
  });
  assert.equal(client.state.status, 'closed');
  assert.equal(sockets.length, 1);
});
