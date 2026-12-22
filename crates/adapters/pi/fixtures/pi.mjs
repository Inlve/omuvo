#!/usr/bin/env node
import { appendFileSync, readFileSync } from 'node:fs';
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
let user;
for await (const line of lines) {
  const command = JSON.parse(line);
  appendFileSync(journal, command.type + (command.since ? ':' + command.since : '') + '\n');
  switch (command.type) {
    case 'get_state':
      reply(command, { sessionId, sessionFile, isStreaming: false, isCompacting: false });
      break;
    case 'get_entries':
      if (command.since && records.at(-1)?.id !== command.since) process.exit(2);
      reply(command, {
        entries: [...(command.since ? [] : records), ...(user ? [user] : [])],
        leafId: user?.id ?? records.at(-1)?.id ?? null,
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
      break;
    case 'prompt':
      user = {
        id: '10000000',
        parentId: records.at(-1)?.id ?? null,
        type: 'message',
        message: { role: 'user', content: command.message },
      };
      reply(command, { disposition: 'started' });
      output({ type: 'message_end', message: user.message });
      break;
    case 'abort':
      reply(command, {});
      output({ type: 'agent_settled', aborted: true });
      break;
    default:
      process.exit(2);
  }
}
