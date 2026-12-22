#!/usr/bin/env node
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

const args = process.argv.slice(2);
const option = (flag) => args[args.indexOf(flag) + 1];
if (args.includes('--version')) {
  console.log('1.9.0');
  process.exit(0);
}

const existing = args.includes('--session') ? option('--session') : undefined;
const records = existing
  ? readFileSync(existing, 'utf8').trimEnd().split('\n').map(JSON.parse)
  : [];
const sessionId = existing ? records.shift().id : option('--session-id');
const sessionFile =
  existing ?? join(option('--session-dir'), `2026-01-01T00-00-00_${sessionId}.jsonl`);
const journal = join(option('--agent-dir'), 'rpc-journal');
const output = (frame) => process.stdout.write(JSON.stringify(frame) + '\n');
const reply = (command, data) =>
  output({ type: 'response', command: command.type, id: command.id, success: true, data });
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
appendFileSync(join(option('--agent-dir'), 'rpc-processes'), process.pid + '\n');
const persist = (entry) => {
  if (!existsSync(sessionFile)) {
    appendFileSync(
      sessionFile,
      JSON.stringify({ type: 'session', version: 3, id: sessionId, cwd: process.cwd() }) + '\n',
    );
  }
  appendFileSync(sessionFile, JSON.stringify(entry) + '\n');
  records.push(entry);
};
const nextId = () => (0x10000000 + records.length).toString(16);
let user;
let settled;
for await (const line of lines) {
  const command = JSON.parse(line);
  appendFileSync(journal, command.type + (command.since ? ':' + command.since : '') + '\n');
  switch (command.type) {
    case 'get_state':
      reply(command, {
        sessionId,
        sessionFile,
        isStreaming: false,
        isCompacting: false,
        pendingMessageCount: 0,
      });
      break;
    case 'get_entries': {
      const index = command.since ? records.findIndex((entry) => entry.id === command.since) : -1;
      if (command.since && index === -1) {
        output({ type: 'response', command: command.type, id: command.id, success: false });
        break;
      }
      reply(command, {
        entries: records.slice(index + 1),
        leafId: records.at(-1)?.id ?? null,
      });
      if (user?.message.content === 'retry then disconnect') {
        output({ type: 'message_start', message: { role: 'assistant' } });
        output({
          type: 'message_update',
          assistantMessageEvent: { type: 'text_delta', delta: 'first attempt' },
        });
        output({
          type: 'message_end',
          message: { role: 'assistant', stopReason: 'error', content: 'stale final reply' },
        });
        output({ type: 'agent_end', willRetry: true });
        output({ type: 'message_start', message: { role: 'assistant' } });
        output({
          type: 'message_update',
          assistantMessageEvent: { type: 'text_delta', delta: 'latest attempt' },
        });
        await new Promise((resolve) => process.stdout.write('', resolve));
        process.exit(0);
      }
      if (user?.message.content === 'simulate premature exit') {
        await new Promise((resolve) => process.stdout.write('', resolve));
        process.exit(0);
      }
      if (user) output({ type: 'agent_end', willRetry: true });
      if (user?.message.content.startsWith('complete ')) {
        const message = { role: 'assistant', stopReason: 'stop', content: user.message.content };
        persist({ id: nextId(), parentId: user.id, type: 'message', message });
        output({ type: 'message_start', message });
        output({ type: 'message_end', message });
        output({ type: 'agent_settled', aborted: false });
        settled = command;
        user = undefined;
      }
      break;
    }
    case 'prompt':
      if (settled) {
        reply(settled, { entries: [], leafId: null });
      }
      user = {
        id: nextId(),
        parentId: records.at(-1)?.id ?? null,
        type: 'message',
        message: { role: 'user', content: command.message },
      };
      persist(user);
      reply(command, { disposition: 'started' });
      if (settled) output({ type: 'agent_settled', aborted: false });
      output({ type: 'message_end', message: user.message });
      break;
    case 'abort':
      reply(command, {});
      output({ type: 'agent_settled', aborted: true });
      user = undefined;
      break;
    default:
      process.exit(2);
  }
}
