#!/usr/bin/env node
import assert from 'node:assert/strict';
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout } from 'node:timers/promises';

const home = process.env.HOME;
const cwd = join(home, 'project');
const path = (name) => join(home, `codex-supervision-${name}`);
const first = !existsSync(path('processes'));
appendFileSync(path('processes'), `${process.pid}\n`);
const emit = (value) => console.log(JSON.stringify(value));
const loaded = new Map();
const history = first
  ? new Map()
  : new Map(
      readFileSync(path('history'), 'utf8')
        .trim()
        .split('\n')
        .map((line) => {
          const thread = JSON.parse(line);
          return [thread.id, thread];
        }),
    );
let threads = 0;

for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  const reply = (result) => emit({ id, result });
  switch (method) {
    case 'initialize':
      if (!first) {
        const deadline = Date.now() + 10_000;
        while (!existsSync(path('recover'))) {
          assert.ok(Date.now() < deadline);
          await setTimeout(10);
        }
      }
      reply({});
      break;
    case 'initialized':
      break;
    case 'thread/list':
      reply({ data: [...history.values()] });
      break;
    case 'thread/read': {
      const thread = history.get(params.threadId) ?? loaded.get(params.threadId);
      assert.ok(thread);
      reply({ thread });
      break;
    }
    case 'thread/start': {
      assert.equal(params.cwd, cwd);
      const thread = { id: `thread-${process.pid}-${++threads}`, cwd, turns: [] };
      loaded.set(thread.id, thread);
      reply({ thread });
      break;
    }
    case 'thread/resume': {
      assert.equal(loaded.has(params.threadId), false);
      const thread = history.get(params.threadId);
      assert.ok(thread);
      loaded.set(thread.id, thread);
      reply({ thread });
      break;
    }
    case 'turn/start': {
      const thread = loaded.get(params.threadId);
      assert.ok(thread);
      const text = params.input[0].text;
      appendFileSync(path('writes'), `${text}\n`);
      if (text === 'disconnect after dispatch') {
        process.exit(1);
      }
      const turn = { id: `turn-${thread.turns.length + 1}`, status: 'completed', items: [] };
      thread.turns.push(turn);
      history.set(thread.id, thread);
      appendFileSync(path('history'), `${JSON.stringify(thread)}\n`);
      emit({
        method: 'turn/started',
        params: { threadId: thread.id, turn: { ...turn, status: 'inProgress' } },
      });
      reply({ turn });
      emit({ method: 'turn/completed', params: { threadId: thread.id, turn } });
      break;
    }
    default:
      assert.fail(`unsupported method ${method}`);
  }
}
