#!/usr/bin/env node
import assert from 'node:assert/strict';
import { appendFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout } from 'node:timers/promises';

const home = process.env.HOME;
appendFileSync(join(home, 'codex-pids'), `${process.pid}\n`);
const emit = (value) => console.log(JSON.stringify(value));
const thread = { id: 'codex-conformance', cwd: join(home, 'project'), turns: [] };
const notify = (method, params) => emit({ method, params: { threadId: thread.id, ...params } });
let loaded = false;
let active = false;

async function finish(turn, text) {
  if (text === 'conformance wait') {
    const gate = join(home, 'codex-continue');
    const deadline = Date.now() + 10_000;
    while (!existsSync(gate)) {
      assert.ok(Date.now() < deadline, 'conformance gate was never opened');
      await setTimeout(10);
    }
  }
  turn.status = 'completed';
  const answer = { type: 'agentMessage', id: `${turn.id}-answer`, text: 'fixture answer' };
  turn.items.push(answer);
  notify('item/completed', { turnId: turn.id, item: answer });
  thread.turns.push(turn);
  active = false;
  notify('turn/completed', { turn });
}

const lines = createInterface({ input: process.stdin });
for await (const line of lines) {
  const { id, method, params } = JSON.parse(line);
  const reply = (result) => emit({ id, result });
  switch (method) {
    case 'initialize':
      reply({});
      break;
    case 'initialized':
      break;
    case 'thread/start':
      assert.equal(params.cwd, thread.cwd);
      loaded = true;
      reply({ thread });
      break;
    case 'thread/read':
      assert.equal(params.threadId, thread.id);
      reply({ thread });
      break;
    case 'thread/resume':
      assert.equal(params.threadId, thread.id);
      assert.equal(loaded, false);
      loaded = true;
      reply({ thread });
      break;
    case 'thread/unsubscribe':
      assert.equal(params.threadId, thread.id);
      assert.equal(active, false);
      loaded = false;
      reply({ status: 'notLoaded' });
      break;
    case 'turn/start': {
      assert.equal(params.threadId, thread.id);
      assert.equal(loaded, true);
      assert.equal(active, false);
      active = true;
      const turnId = `turn-${thread.turns.length + 1}`;
      const turn = {
        id: turnId,
        status: 'inProgress',
        items: [{ type: 'userMessage', id: `${turnId}-user`, content: params.input }],
      };
      notify('turn/started', { turn });
      notify('item/completed', { turnId, item: turn.items[0] });
      reply({ turn });
      void finish(turn, params.input[0].text);
      break;
    }
    default:
      assert.fail(`unsupported method ${method}`);
  }
}
