#!/usr/bin/env node
import assert from 'node:assert/strict';
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout } from 'node:timers/promises';

const args = process.argv.slice(2);
const option = (flag) => args[args.indexOf(flag) + 1];
if (args.includes('--version')) {
  console.log('1.9.0');
  process.exit(0);
}

const config = option('--agent-dir');
const existing = args.includes('--session') ? option('--session') : undefined;
const sessionFile =
  existing ?? join(option('--session-dir'), `2026-01-01T00-00-00_${option('--session-id')}.jsonl`);
const entries = existing
  ? readFileSync(existing, 'utf8').trimEnd().split('\n').map(JSON.parse)
  : [];
const header = entries.shift() ?? {
  type: 'session',
  version: 3,
  id: option('--session-id'),
  cwd: process.cwd(),
  timestamp: '2026-01-01T00:00:00.000Z',
};

appendFileSync(join(config, 'fixture-pids'), `${process.pid}\n`);
const emit = (value) => console.log(JSON.stringify(value));
const reply = (command, data) =>
  emit({ type: 'response', command: command.type, id: command.id, success: true, data });
const record = (message) => {
  if (entries.length === 0 && !existing) appendFileSync(sessionFile, JSON.stringify(header) + '\n');
  const entry = {
    type: 'message',
    id: (entries.length + 1).toString(16).padStart(8, '0'),
    parentId: entries.at(-1)?.id ?? null,
    timestamp: header.timestamp,
    message,
  };
  entries.push(entry);
  appendFileSync(sessionFile, JSON.stringify(entry) + '\n');
};
let active = false;
let prompt;

async function finish() {
  if (prompt === 'conformance wait') {
    const gate = join(config, 'conformance-continue');
    const deadline = Date.now() + 10_000;
    while (!existsSync(gate)) {
      assert.ok(Date.now() < deadline, 'conformance gate was never opened');
      await setTimeout(10);
    }
  }
  const message = {
    role: 'assistant',
    stopReason: 'stop',
    content: [{ type: 'text', text: 'fixture answer' }],
  };
  emit({ type: 'message_start', message: { role: 'assistant' } });
  record(message);
  emit({ type: 'message_end', message });
  active = false;
  emit({ type: 'agent_settled', aborted: false });
}

const lines = createInterface({ input: process.stdin });
for await (const line of lines) {
  const command = JSON.parse(line);
  switch (command.type) {
    case 'get_state':
      reply(command, {
        sessionId: header.id,
        sessionFile,
        isStreaming: active,
        isCompacting: false,
        pendingMessageCount: 0,
      });
      break;
    case 'get_entries': {
      const index = entries.findIndex((entry) => entry.id === command.since);
      assert.ok(!command.since || index >= 0);
      reply(command, { entries: entries.slice(index + 1), leafId: entries.at(-1)?.id ?? null });
      if (active && prompt !== 'conformance stop' && entries.at(-1)?.message.role === 'user')
        void finish();
      break;
    }
    case 'prompt': {
      assert.equal(active, false);
      active = true;
      prompt = command.message;
      const message = { role: 'user', content: prompt };
      record(message);
      reply(command, { disposition: 'started' });
      emit({ type: 'message_end', message });
      break;
    }
    case 'abort':
      assert.equal(active, true);
      active = false;
      reply(command, {});
      emit({ type: 'agent_settled', aborted: true });
      break;
    default:
      assert.fail(`unsupported command ${command.type}`);
  }
}
appendFileSync(join(config, 'fixture-exits'), `${process.pid}\n`);
